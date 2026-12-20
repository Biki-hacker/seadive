use std::io::{Cursor, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use seadive_core::{CapturedFrame, Rect, ScreenPoint, WindowId, WindowInfo};
use seadive_perception::DesktopObservation;
use seadive_safety::redact_secrets_cow;
use serde::{Deserialize, Serialize};

use crate::error::IntelligenceError;
use crate::preprocess::{PromptPreprocessResult, score_element_with_instruction_tokens};
use crate::som::UiSection;

const MAX_INSTRUCTION_CHARS: usize = 2_048;
const MAX_WINDOW_TITLE_CHARS: usize = 180;
const MAX_ELEMENT_NAME_CHARS: usize = 160;
const MAX_AUTOMATION_ID_CHARS: usize = 96;
const MAX_BROWSER_URL_CHARS: usize = 512;
const MAX_BROWSER_TEXT_CHARS: usize = 160;
const MAX_RECENT_RESULT_CHARS: usize = 1_200;

const fn is_false(b: &bool) -> bool {
    !*b
}

const fn is_true(b: &bool) -> bool {
    *b
}

const fn default_true() -> bool {
    true
}

fn cap_chars(text: &str, max_chars: usize) -> String {
    // Byte length is an upper bound on UTF-8 char count: skip full char scan when short.
    if text.len() <= max_chars || text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
}

fn redacted_capped(text: &str, max_chars: usize) -> String {
    let redacted = redact_secrets_cow(text);
    cap_chars(&redacted, max_chars)
}

/// Compact active/target or open window descriptor transmitted to a reasoning provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactWindow {
    pub id: WindowId,
    pub title: String,
    pub process_name: Option<String>,
    pub rect: Rect,
    pub dpi: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_minimized: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_foreground: bool,
}

fn to_compact_window(w: &WindowInfo) -> CompactWindow {
    CompactWindow {
        id: w.id,
        title: redacted_capped(&w.title, MAX_WINDOW_TITLE_CHARS),
        process_name: w.process_name.as_deref().map(|p| cap_chars(p, 64)),
        rect: w.rect,
        dpi: w.dpi,
        is_minimized: w.is_minimized,
        is_foreground: w.is_foreground,
    }
}

/// Compact UI element descriptor minimizing token footprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactElement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<usize>,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub automation_id: String,
    pub control_type: i32,
    pub control_type_name: String,
    pub rect: Rect,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub is_enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_focus: bool,
}

/// Compact interactive DOM element descriptor from an active CDP browser tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactBrowserElement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<usize>,
    pub selector: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub input_type: String,
}

/// Compact active browser tab context attached when a local CDP port is reachable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactBrowserContext {
    pub port: u16,
    pub target_id: String,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_state: Option<String>,
    pub elements: Vec<CompactBrowserElement>,
}

/// Visual grounding mark fusing UIA, Windows OCR, or icon detection for Set-of-Marks (SoM).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactSomMark {
    pub id: usize,
    pub source: String,
    pub label: String,
    pub rect: Rect,
    pub center: ScreenPoint,
}

/// Task-specific, redacted context sent to [`crate::IntelligenceProvider`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompactContext {
    pub instruction: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_window: Option<CompactWindow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<CompactWindow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<CompactElement>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub som_marks: Vec<CompactSomMark>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<UiSection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser: Option<CompactBrowserContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preprocess: Option<PromptPreprocessResult>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_results: Vec<String>,
    #[serde(skip_serializing)]
    pub screenshot: Option<CapturedFrame>,
}

impl CompactContext {
    /// Attaches compact redacted browser DOM metadata to the context.
    #[must_use]
    pub fn with_browser(mut self, mut browser: CompactBrowserContext) -> Self {
        browser.title = redacted_capped(&browser.title, MAX_WINDOW_TITLE_CHARS);
        browser.url = redacted_capped(&browser.url, MAX_BROWSER_URL_CHARS);
        browser.page_state = browser
            .page_state
            .map(|s| redacted_capped(&s, MAX_BROWSER_TEXT_CHARS * 2));
        for el in &mut browser.elements {
            el.selector = cap_chars(&el.selector, MAX_ELEMENT_NAME_CHARS);
            el.tag = cap_chars(&el.tag, 24);
            el.role = cap_chars(&el.role, 32);
            el.input_type = cap_chars(&el.input_type, 24);
            el.label = redacted_capped(&el.label, MAX_BROWSER_TEXT_CHARS);
            el.text = redacted_capped(&el.text, MAX_BROWSER_TEXT_CHARS);
        }
        self.browser = Some(browser);
        self
    }

    /// Attaches Set-of-Marks visual grounding entries cleanly redacted before serialization.
    #[must_use]
    pub fn with_som_marks(mut self, mut marks: Vec<CompactSomMark>) -> Self {
        for mark in &mut marks {
            mark.label = redacted_capped(&mark.label, MAX_ELEMENT_NAME_CHARS);
        }
        self.som_marks = marks;
        self
    }

    /// Attaches local NLP prompt preprocessing metadata and constraints (redacting any copied secrets).
    #[must_use]
    pub fn with_preprocess(mut self, mut preprocess: PromptPreprocessResult) -> Self {
        for clause in &mut preprocess.clauses {
            *clause = redacted_capped(clause, MAX_ELEMENT_NAME_CHARS);
        }
        for lit in &mut preprocess.quoted_literals {
            *lit = redacted_capped(lit, MAX_ELEMENT_NAME_CHARS);
        }
        for phrase in &mut preprocess.target_phrases {
            *phrase = redacted_capped(phrase, MAX_ELEMENT_NAME_CHARS);
        }
        if let Some(app) = preprocess.app_intent.as_mut() {
            app.app_query = redacted_capped(&app.app_query, MAX_ELEMENT_NAME_CHARS);
        }
        if let Some(br) = preprocess.browser_intent.as_mut()
            && let Some(url) = br.url_hint.as_mut()
        {
            *url = redacted_capped(url, MAX_BROWSER_URL_CHARS);
        }
        self.preprocess = Some(preprocess);
        self
    }
}

/// Constructs a compact, secret-redacted context scoped strictly to the target observation.
#[must_use]
pub fn build_compact_context(
    instruction: &str,
    obs: &DesktopObservation,
    recent_results: &[String],
    max_elements: usize,
    screenshot: Option<CapturedFrame>,
) -> CompactContext {
    build_compact_context_with_targets(
        instruction,
        &[],
        obs,
        recent_results,
        max_elements,
        screenshot,
    )
}

/// Constructs a compact context using precomputed [`crate::PromptAnalysis::target_phrases`]
/// so the most relevant UIA elements rank into the top budget slots on Turn 1.
#[must_use]
pub fn build_compact_context_with_analysis(
    instruction: &str,
    analysis: &crate::preprocess::PromptAnalysis,
    obs: &DesktopObservation,
    recent_results: &[String],
    max_elements: usize,
    screenshot: Option<CapturedFrame>,
) -> CompactContext {
    build_compact_context_with_targets(
        instruction,
        &analysis.target_phrases,
        obs,
        recent_results,
        max_elements,
        screenshot,
    )
}

fn build_compact_context_with_targets(
    instruction: &str,
    target_phrases: &[String],
    obs: &DesktopObservation,
    recent_results: &[String],
    max_elements: usize,
    screenshot: Option<CapturedFrame>,
) -> CompactContext {
    let win_ref = obs.target_window.as_ref().or(obs.active_window.as_ref());
    let active_window = win_ref.map(to_compact_window);
    let mut windows: Vec<CompactWindow> =
        obs.windows.iter().take(20).map(to_compact_window).collect();
    if let Some(fg) = active_window.as_ref()
        && !windows.iter().any(|w| w.id == fg.id)
        && obs.windows.iter().skip(20).any(|w| w.id == fg.id)
    {
        if windows.len() >= 20 {
            windows.pop();
        }
        windows.push(fg.clone());
    }

    let classify_tier = |n: &seadive_core::UiTreeNode| -> u8 {
        if !n.element.bounding_rect.is_valid() || !n.element.is_enabled || n.element.is_offscreen {
            return 3;
        }
        let ct = n.element.control_type_name.to_ascii_lowercase();
        let name_l = n.element.name.to_ascii_lowercase();
        let is_high_signal_control = matches!(
            ct.as_str(),
            "button"
                | "radiobutton"
                | "checkbox"
                | "edit"
                | "combobox"
                | "menuitem"
                | "tabitem"
                | "hyperlink"
                | "splitbutton"
        );
        let is_named_canvas_group = matches!(ct.as_str(), "group" | "pane" | "custom" | "image")
            && ((!n.element.automation_id.trim().is_empty()
                && (n.element.bounding_rect.width() >= 240
                    || n.element.automation_id.eq_ignore_ascii_case("image")))
                || name_l.contains("canvas"));
        if is_high_signal_control || is_named_canvas_group {
            return 0;
        }
        if matches!(ct.as_str(), "window" | "region" | "group") {
            return 2;
        }
        if ct == "pane"
            && (n.element.bounding_rect.width() < 240 || n.element.bounding_rect.height() < 180)
        {
            return 2;
        }
        1
    };

    let inst_toks: Vec<&str> = instruction
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let mut candidates: Vec<(u8, u32, &seadive_core::UiTreeNode)> = obs
        .tree
        .iter()
        .map(|node| {
            let tier = classify_tier(node);
            let rel = score_element_with_instruction_tokens(
                &inst_toks,
                target_phrases,
                &node.element.name,
                tier == 0,
            )
            .max(if node.element.has_keyboard_focus {
                50
            } else {
                0
            });
            (tier, rel, node)
        })
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));

    let mut elements = Vec::with_capacity(max_elements.min(candidates.len()));
    for (_, _, node) in candidates.into_iter().take(max_elements) {
        elements.push(CompactElement {
            id: None,
            name: redacted_capped(&node.element.name, MAX_ELEMENT_NAME_CHARS),
            automation_id: cap_chars(&node.element.automation_id, MAX_AUTOMATION_ID_CHARS),
            control_type: node.element.control_type,
            control_type_name: cap_chars(&node.element.control_type_name, 32),
            rect: node.element.bounding_rect,
            is_enabled: node.element.is_enabled,
            has_focus: node.element.has_keyboard_focus,
        });
    }

    let redacted_results = recent_results
        .iter()
        .take(16)
        .map(|entry| redacted_capped(entry, MAX_RECENT_RESULT_CHARS))
        .collect();

    CompactContext {
        instruction: redacted_capped(instruction, MAX_INSTRUCTION_CHARS),
        active_window,
        windows,
        elements,
        som_marks: Vec::new(),
        sections: Vec::new(),
        browser: None,
        preprocess: None,
        recent_results: redacted_results,
        screenshot,
    }
}

/// Assigns non-overlapping integer `id`s to `ctx.elements` and `ctx.browser.elements`
/// continuing after `ctx.som_marks` IDs so models can target any element with `element_id`.
pub fn assign_unified_element_ids(ctx: &mut CompactContext) {
    let mut next_id = ctx
        .som_marks
        .iter()
        .map(|m| m.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    for el in &mut ctx.elements {
        el.id = Some(next_id);
        next_id = next_id.saturating_add(1);
    }
    if let Some(br) = ctx.browser.as_mut() {
        for dom in &mut br.elements {
            dom.id = Some(next_id);
            next_id = next_id.saturating_add(1);
        }
    }
}

/// Downscales oversized/HiDPI screenshots so the longest edge is at most `max_long_edge`,
/// returning `(scaled_frame, scale_x, scale_y)` where `physical_coord = scaled_coord * scale`.
#[must_use]
pub fn downscale_frame_for_vlm(
    frame: &CapturedFrame,
    max_long_edge: u32,
) -> (CapturedFrame, f64, f64) {
    let expected = CapturedFrame::expected_len(frame.width, frame.height);
    if frame.width == 0
        || frame.height == 0
        || max_long_edge == 0
        || frame.bgra_pixels.len() != expected
        || frame.width.max(frame.height) <= max_long_edge
    {
        return (frame.clone(), 1.0, 1.0);
    }

    let sw = frame.width;
    let sh = frame.height;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (dw, dh) = if sw >= sh {
        let ratio = f64::from(max_long_edge) / f64::from(sw);
        (
            max_long_edge.max(1),
            ((f64::from(sh) * ratio).round() as u32).max(1),
        )
    } else {
        let ratio = f64::from(max_long_edge) / f64::from(sh);
        (
            ((f64::from(sw) * ratio).round() as u32).max(1),
            max_long_edge.max(1),
        )
    };

    let scale_x = f64::from(sw) / f64::from(dw);
    let scale_y = f64::from(sh) / f64::from(dh);
    let sw_us = sw as usize;
    let sh_us = sh as usize;
    let dw_us = dw as usize;
    let dh_us = dh as usize;
    let src_row_bytes = sw_us * 4;
    let dst_row_bytes = dw_us * 4;

    let mut x_spans = Vec::with_capacity(dw_us);
    for dx in 0..dw {
        let sx0 = ((u64::from(dx) * u64::from(sw)) / u64::from(dw)) as usize;
        let sx1 = (((u64::from(dx + 1) * u64::from(sw)).div_ceil(u64::from(dw))) as usize)
            .max(sx0 + 1)
            .min(sw_us);
        x_spans.push((sx0, sx1));
    }

    let mut y_spans = Vec::with_capacity(dh_us);
    for dy in 0..dh {
        let sy0 = ((u64::from(dy) * u64::from(sh)) / u64::from(dh)) as usize;
        let sy1 = (((u64::from(dy + 1) * u64::from(sh)).div_ceil(u64::from(dh))) as usize)
            .max(sy0 + 1)
            .min(sh_us);
        y_spans.push((sy0, sy1));
    }

    // Exact fixed-point reciprocals `(2^32 + c - 1) / c` give bit-identical `sum / count` for c <= 256.
    const RECIP_SHIFT: u32 = 32;
    let mut inv_lut = [0u64; 257];
    for (c, slot) in inv_lut.iter_mut().enumerate().skip(1) {
        *slot = (1u64 << RECIP_SHIFT).div_ceil(c as u64);
    }

    #[inline(always)]
    fn quantize_sum(sum: u64, count: usize, inv_lut: &[u64; 257]) -> u8 {
        if let Some(&inv) = inv_lut.get(count) {
            ((sum * inv) >> RECIP_SHIFT) as u8
        } else {
            (sum / count as u64) as u8
        }
    }

    let mut dst = vec![0u8; CapturedFrame::expected_len(dw, dh)];
    let src = &frame.bgra_pixels;

    for (dy, &(sy0, sy1)) in y_spans.iter().enumerate() {
        let dst_row = &mut dst[dy * dst_row_bytes..(dy + 1) * dst_row_bytes];
        let y_count = sy1 - sy0;

        if y_count == 1 {
            let row0 = &src[sy0 * src_row_bytes..(sy0 + 1) * src_row_bytes];
            for (&(sx0, sx1), dst_px) in x_spans.iter().zip(dst_row.chunks_exact_mut(4)) {
                let x_count = sx1 - sx0;
                if x_count == 1 {
                    let p = sx0 * 4;
                    dst_px.copy_from_slice(&row0[p..p + 4]);
                } else if x_count == 2 {
                    let p = sx0 * 4;
                    dst_px[0] = ((u16::from(row0[p]) + u16::from(row0[p + 4])) >> 1) as u8;
                    dst_px[1] = ((u16::from(row0[p + 1]) + u16::from(row0[p + 5])) >> 1) as u8;
                    dst_px[2] = ((u16::from(row0[p + 2]) + u16::from(row0[p + 6])) >> 1) as u8;
                    dst_px[3] = ((u16::from(row0[p + 3]) + u16::from(row0[p + 7])) >> 1) as u8;
                } else {
                    let (mut sb, mut sg, mut sr, mut sa) = (0u64, 0u64, 0u64, 0u64);
                    for px in row0[sx0 * 4..sx1 * 4].chunks_exact(4) {
                        sb += u64::from(px[0]);
                        sg += u64::from(px[1]);
                        sr += u64::from(px[2]);
                        sa += u64::from(px[3]);
                    }
                    dst_px[0] = quantize_sum(sb, x_count, &inv_lut);
                    dst_px[1] = quantize_sum(sg, x_count, &inv_lut);
                    dst_px[2] = quantize_sum(sr, x_count, &inv_lut);
                    dst_px[3] = quantize_sum(sa, x_count, &inv_lut);
                }
            }
            continue;
        }

        if y_count == 2 {
            let row0 = &src[sy0 * src_row_bytes..(sy0 + 1) * src_row_bytes];
            let row1 = &src[(sy0 + 1) * src_row_bytes..(sy0 + 2) * src_row_bytes];
            for (&(sx0, sx1), dst_px) in x_spans.iter().zip(dst_row.chunks_exact_mut(4)) {
                let x_count = sx1 - sx0;
                if x_count == 1 {
                    let p = sx0 * 4;
                    dst_px[0] = ((u16::from(row0[p]) + u16::from(row1[p])) >> 1) as u8;
                    dst_px[1] = ((u16::from(row0[p + 1]) + u16::from(row1[p + 1])) >> 1) as u8;
                    dst_px[2] = ((u16::from(row0[p + 2]) + u16::from(row1[p + 2])) >> 1) as u8;
                    dst_px[3] = ((u16::from(row0[p + 3]) + u16::from(row1[p + 3])) >> 1) as u8;
                } else if x_count == 2 {
                    let p = sx0 * 4;
                    dst_px[0] = ((u16::from(row0[p])
                        + u16::from(row0[p + 4])
                        + u16::from(row1[p])
                        + u16::from(row1[p + 4]))
                        >> 2) as u8;
                    dst_px[1] = ((u16::from(row0[p + 1])
                        + u16::from(row0[p + 5])
                        + u16::from(row1[p + 1])
                        + u16::from(row1[p + 5]))
                        >> 2) as u8;
                    dst_px[2] = ((u16::from(row0[p + 2])
                        + u16::from(row0[p + 6])
                        + u16::from(row1[p + 2])
                        + u16::from(row1[p + 6]))
                        >> 2) as u8;
                    dst_px[3] = ((u16::from(row0[p + 3])
                        + u16::from(row0[p + 7])
                        + u16::from(row1[p + 3])
                        + u16::from(row1[p + 7]))
                        >> 2) as u8;
                } else {
                    let (mut sb, mut sg, mut sr, mut sa) = (0u64, 0u64, 0u64, 0u64);
                    for (p0, p1) in row0[sx0 * 4..sx1 * 4]
                        .chunks_exact(4)
                        .zip(row1[sx0 * 4..sx1 * 4].chunks_exact(4))
                    {
                        sb += u64::from(p0[0]) + u64::from(p1[0]);
                        sg += u64::from(p0[1]) + u64::from(p1[1]);
                        sr += u64::from(p0[2]) + u64::from(p1[2]);
                        sa += u64::from(p0[3]) + u64::from(p1[3]);
                    }
                    let count = 2 * x_count;
                    dst_px[0] = quantize_sum(sb, count, &inv_lut);
                    dst_px[1] = quantize_sum(sg, count, &inv_lut);
                    dst_px[2] = quantize_sum(sr, count, &inv_lut);
                    dst_px[3] = quantize_sum(sa, count, &inv_lut);
                }
            }
            continue;
        }

        for (&(sx0, sx1), dst_px) in x_spans.iter().zip(dst_row.chunks_exact_mut(4)) {
            let (mut sb, mut sg, mut sr, mut sa) = (0u64, 0u64, 0u64, 0u64);
            let x_count = sx1 - sx0;
            for sy in sy0..sy1 {
                let row = &src[sy * src_row_bytes + sx0 * 4..sy * src_row_bytes + sx1 * 4];
                for px in row.chunks_exact(4) {
                    sb += u64::from(px[0]);
                    sg += u64::from(px[1]);
                    sr += u64::from(px[2]);
                    sa += u64::from(px[3]);
                }
            }
            let count = y_count * x_count;
            dst_px[0] = quantize_sum(sb, count, &inv_lut);
            dst_px[1] = quantize_sum(sg, count, &inv_lut);
            dst_px[2] = quantize_sum(sr, count, &inv_lut);
            dst_px[3] = quantize_sum(sa, count, &inv_lut);
        }
    }

    (
        CapturedFrame {
            width: dw,
            height: dh,
            bgra_pixels: dst,
        },
        scale_x,
        scale_y,
    )
}

/// Encodes a BGRA8 [`CapturedFrame`] into raw PNG bytes.
pub fn encode_frame_png_bytes(frame: &CapturedFrame) -> Result<Vec<u8>, IntelligenceError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(IntelligenceError::ContextError {
            reason: "cannot encode empty frame".to_string(),
        });
    }
    let expected = CapturedFrame::expected_len(frame.width, frame.height);
    if frame.bgra_pixels.len() != expected {
        return Err(IntelligenceError::ContextError {
            reason: format!(
                "frame buffer length {} does not match {}x{} ({expected} bytes)",
                frame.bgra_pixels.len(),
                frame.width,
                frame.height
            ),
        });
    }

    let w_us = frame.width as usize;
    let h_us = frame.height as usize;
    let rgb_len = w_us.saturating_mul(h_us).saturating_mul(3);
    let src_row_bytes = w_us * 4;
    let dst_row_bytes = w_us * 3;
    const STRIPE_ROWS: usize = 16;
    let mut stripe_rgb = vec![0u8; dst_row_bytes * STRIPE_ROWS.min(h_us)];

    // Stream BGRA -> RGB stripes directly into DEFLATE Level(1) + Sub filter (~4-5x faster CPU
    // than Balanced+Adaptive while avoiding a multi-megabyte full-frame RGB allocation).
    let mut png_bytes = Vec::with_capacity((rgb_len / 12).max(4096));
    {
        let cursor = Cursor::new(&mut png_bytes);
        let mut encoder = png::Encoder::new(cursor, frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_deflate_compression(png::DeflateCompression::Level(1));
        encoder.set_filter(png::Filter::Sub);
        let mut writer = encoder
            .write_header()
            .map_err(|e| IntelligenceError::ContextError {
                reason: format!("PNG header error: {e}"),
            })?;
        let mut stream = writer.stream_writer_with_size(64 * 1024).map_err(|e| {
            IntelligenceError::ContextError {
                reason: format!("PNG stream writer error: {e}"),
            }
        })?;

        for src_chunk in frame.bgra_pixels.chunks(src_row_bytes * STRIPE_ROWS) {
            let chunk_pixels = src_chunk.len() / 4;
            let dst_slice = &mut stripe_rgb[..chunk_pixels * 3];
            for (src, dst) in src_chunk.chunks_exact(4).zip(dst_slice.chunks_exact_mut(3)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
            }
            stream
                .write_all(dst_slice)
                .map_err(|e| IntelligenceError::ContextError {
                    reason: format!("PNG encode error: {e}"),
                })?;
        }
        stream
            .finish()
            .map_err(|e| IntelligenceError::ContextError {
                reason: format!("PNG finish error: {e}"),
            })?;
    }
    Ok(png_bytes)
}

/// Encodes a BGRA8 [`CapturedFrame`] into a `data:image/png;base64,...` URL for vision fallback.
pub fn encode_frame_png_data_url(frame: &CapturedFrame) -> Result<String, IntelligenceError> {
    let png_bytes = encode_frame_png_bytes(frame)?;
    let b64_len = png_bytes.len().div_ceil(3) * 4;
    let mut url = String::with_capacity("data:image/png;base64,".len() + b64_len);
    url.push_str("data:image/png;base64,");
    STANDARD.encode_string(&png_bytes, &mut url);
    Ok(url)
}
