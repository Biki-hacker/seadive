//! Strict static SVG sanitizer and 100% CPU-only `resvg` + `tiny-skia` rasterizer with bounded cache.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, OnceLock};

use resvg::{tiny_skia, usvg};

pub(crate) const MAX_SVG_BYTES: usize = 32_768;
pub(crate) const MAX_SVG_DIM: u32 = 2_048;
pub(crate) const MAX_SVG_ELEMENTS: usize = 512;
pub(crate) const MAX_SVG_DEPTH: usize = 24;
const MAX_CACHE_ENTRIES: usize = 16;

const BLOCKED_TAGS: &[&str] = &[
    "script",
    "foreignobject",
    "iframe",
    "object",
    "embed",
    "audio",
    "video",
    "image",
    "feimage",
    "animate",
    "animatetransform",
    "animatemotion",
    "set",
    "link",
];

/// Cached premultiplied BGRA8 bitmap rasterized purely on CPU from sanitized SVG markup.
#[derive(Debug, Clone)]
pub(crate) struct CachedSvgBitmap {
    pub key: u64,
    pub width: u32,
    pub height: u32,
    pub bgra_premul: Vec<u8>,
}

/// Bounded ring/LRU cache owned by the overlay thread (zero shared locks during rendering).
#[derive(Debug, Default)]
pub(crate) struct SvgBitmapCache {
    entries: Vec<CachedSvgBitmap>,
}

impl SvgBitmapCache {
    pub(crate) fn get_or_render(
        &mut self,
        svg: &str,
        width: u32,
        height: u32,
    ) -> Option<&CachedSvgBitmap> {
        let w = width.clamp(1, MAX_SVG_DIM);
        let h = height.clamp(1, MAX_SVG_DIM);
        let mut hasher = DefaultHasher::new();
        svg.hash(&mut hasher);
        w.hash(&mut hasher);
        h.hash(&mut hasher);
        let key = hasher.finish();

        if let Some(pos) = self.entries.iter().position(|e| e.key == key) {
            let item = self.entries.remove(pos);
            self.entries.push(item);
            return self.entries.last();
        }
        let bgra_premul = render_sanitized_svg_bgra(svg, w, h)?;
        if self.entries.len() >= MAX_CACHE_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push(CachedSvgBitmap {
            key,
            width: w,
            height: h,
            bgra_premul,
        });
        self.entries.last()
    }
}

fn shared_fontdb() -> &'static Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        db.set_sans_serif_family("Segoe UI");
        db.set_serif_family("Georgia");
        db.set_monospace_family("Cascadia Mono");
        Arc::new(db)
    })
}

/// Validates untrusted LLM-generated SVG markup before `usvg` parses it.
/// Blocks XXE, scripts, foreignObject, event handlers, external URLs/files, and oversized DOMs.
pub(crate) fn sanitize_static_svg(raw: &str) -> Result<(), &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("empty svg markup");
    }
    if trimmed.len() > MAX_SVG_BYTES {
        return Err("svg exceeds max byte budget");
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err("doctype/entity declarations are forbidden in overlay svg");
    }
    if !lower.contains("<svg") {
        return Err("missing <svg> root element");
    }
    if lower.contains("javascript:") || lower.contains("vbscript:") || lower.contains("file:") {
        return Err("forbidden script or file URI scheme in svg");
    }
    if lower.contains("http://") || lower.contains("https://") || lower.contains("ftp://") {
        // Allow only the standard W3C SVG/xlink namespace declarations, never external resource URLs.
        let stripped = lower
            .replace("http://www.w3.org/2000/svg", "")
            .replace("https://www.w3.org/2000/svg", "")
            .replace("http://www.w3.org/1999/xlink", "")
            .replace("https://www.w3.org/1999/xlink", "");
        if stripped.contains("http://")
            || stripped.contains("https://")
            || stripped.contains("ftp://")
        {
            return Err("external URLs are forbidden in overlay svg");
        }
    }
    if lower.contains("data:") {
        return Err("data URIs are forbidden in overlay svg");
    }

    // Check `url(...)` references permit internal `#id` fragments only.
    let mut scan = lower.as_str();
    while let Some(pos) = scan.find("url(") {
        let rest = &scan[pos + 4..];
        let end = rest.find(')').ok_or("unterminated url() in svg")?;
        let inner = rest[..end].trim().trim_matches(|c| c == '"' || c == '\'');
        if !inner.starts_with('#') {
            return Err("non-fragment url() reference is forbidden in overlay svg");
        }
        scan = &rest[end + 1..];
    }

    // Lightweight tag & attribute scan counting elements, nesting depth, blocked tags, and `on*=` handlers.
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    let mut elem_count = 0usize;
    let mut depth = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            let rel_end = lower[i + 4..]
                .find("-->")
                .ok_or("unterminated svg comment")?;
            i = i + 4 + rel_end + 3;
            continue;
        }
        if bytes[i..].starts_with(b"<?") {
            let rel_end = lower[i + 2..]
                .find("?>")
                .ok_or("unterminated svg processing instruction")?;
            i = i + 2 + rel_end + 2;
            continue;
        }
        let closing = bytes.get(i + 1) == Some(&b'/');
        let tag_start = if closing { i + 2 } else { i + 1 };
        let mut t = tag_start;
        while t < bytes.len()
            && (bytes[t].is_ascii_alphanumeric() || matches!(bytes[t], b':' | b'-' | b'_'))
        {
            t += 1;
        }
        let tag_name = &lower[tag_start..t];
        let tag_end_rel = lower[t..].find('>').ok_or("unterminated svg tag")?;
        let tag_end = t + tag_end_rel;
        let attrs = &lower[t..tag_end];
        let self_closing = attrs.trim_end().ends_with('/');

        if !closing {
            let local_tag = tag_name.rsplit(':').next().unwrap_or(tag_name);
            if BLOCKED_TAGS.contains(&local_tag) {
                return Err("forbidden element in overlay svg");
            }
            elem_count += 1;
            if elem_count > MAX_SVG_ELEMENTS {
                return Err("svg element count exceeds budget");
            }
            if !self_closing {
                depth += 1;
                if depth > MAX_SVG_DEPTH {
                    return Err("svg nesting depth exceeds budget");
                }
            }
            if has_forbidden_attr(attrs) {
                return Err("forbidden attribute in overlay svg");
            }
        } else {
            depth = depth.saturating_sub(1);
        }
        i = tag_end + 1;
    }

    Ok(())
}

fn has_forbidden_attr(attrs: &str) -> bool {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b'_' | b':'))
        {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val_start = i;
        let val = if i < bytes.len() && matches!(bytes[i], b'"' | b'\'') {
            let quote = bytes[i];
            i += 1;
            let content_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let v = &attrs[content_start..i];
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                i += 1;
            }
            &attrs[val_start..i]
        };

        if name.starts_with("on") || name == "src" {
            return true;
        }
        if (name == "href" || name == "xlink:href") && !val.trim().starts_with('#') {
            return true;
        }
    }
    false
}

/// Rasterizes sanitized SVG markup into premultiplied BGRA8 pixels on CPU (`resvg` + `tiny-skia`).
fn render_sanitized_svg_bgra(raw: &str, width: u32, height: u32) -> Option<Vec<u8>> {
    if let Err(reason) = sanitize_static_svg(raw) {
        tracing::warn!("blocked overlay svg: {reason}");
        return None;
    }

    // Belt-and-suspenders: block all `<image>` data/path resolvers in `usvg`.
    let blocked_data: usvg::ImageHrefDataResolverFn<'static> = Box::new(|_mime, _data, _opt| None);
    let blocked_string: usvg::ImageHrefStringResolverFn<'static> = Box::new(|_href, _opt| None);
    let opt = usvg::Options {
        resources_dir: None,
        fontdb: Arc::clone(shared_fontdb()),
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: blocked_data,
            resolve_string: blocked_string,
        },
        ..Default::default()
    };

    let tree = usvg::Tree::from_str(raw.trim(), &opt).ok()?;
    let tree_size = tree.size();
    let tw = tree_size.width();
    let th = tree_size.height();
    if tw <= 0.0 || th <= 0.0 || !tw.is_finite() || !th.is_finite() {
        return None;
    }

    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    let scale = (width as f32 / tw).min(height as f32 / th);
    let tx = (width as f32 - tw * scale) * 0.5;
    let ty = (height as f32 - th * scale) * 0.5;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // Convert `tiny-skia` premultiplied RGBA8 into Direct2D premultiplied BGRA8.
    let mut bgra = pixmap.take();
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(bgra)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_blocks_dangerous_svg_constructs() {
        assert!(sanitize_static_svg(
            r#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///C:/Windows/win.ini">]><svg xmlns="http://www.w3.org/2000/svg"></svg>"#
        )
        .is_err());
        assert!(
            sanitize_static_svg(
                r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#
            )
            .is_err()
        );
        assert!(sanitize_static_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10" onclick="alert(1)"/></svg>"#
        )
        .is_err());
        assert!(sanitize_static_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="https://evil.example/x.png"/></svg>"#
        )
        .is_err());
        assert!(sanitize_static_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><foreignObject width="10" height="10"></foreignObject></svg>"#
        )
        .is_err());
        assert!(sanitize_static_svg(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0 L10 10" fill="url(https://evil.example/g)"/></svg>"#
        )
        .is_err());
    }

    #[test]
    fn sanitizer_allows_safe_static_svg_and_renders_cpu_bgra() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
            <defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#38BDF8"/><stop offset="100%" stop-color="#34D399"/></linearGradient></defs>
            <circle cx="50" cy="50" r="40" fill="url(#g)"/>
            <text x="50" y="55" font-size="18" text-anchor="middle" fill="#FFFFFF">OK</text>
        </svg>"##;
        assert!(sanitize_static_svg(svg).is_ok());
        let mut cache = SvgBitmapCache::default();
        let bmp = cache.get_or_render(svg, 96, 96);
        assert!(bmp.is_some());
        let pixels = &bmp.unwrap_or_else(|| unreachable!()).bgra_premul;
        assert_eq!(pixels.len(), 96 * 96 * 4);
        assert!(pixels.chunks_exact(4).any(|px| px[3] > 200));
    }
}
