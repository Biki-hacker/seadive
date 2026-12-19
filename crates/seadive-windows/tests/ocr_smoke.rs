use std::ffi::c_void;
use std::mem::size_of;
use std::sync::Arc;

use seadive_core::{CapturedFrame, ScreenPoint};
use seadive_windows::{recognize_frame_text, recognize_frame_text_shared};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DIB_RGB_COLORS, DT_LEFT, DT_WORDBREAK, DeleteDC, DeleteObject, DrawTextW, FONT_CHARSET,
    FONT_CLIP_PRECISION, FONT_OUTPUT_PRECISION, FONT_QUALITY, FW_BOLD, HBITMAP, HDC, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::core::w;

#[allow(unsafe_code)]
fn render_synthetic_text_frame(width: i32, height: i32, label: &str) -> CapturedFrame {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: Standard offscreen memory DC and top-down 32-bit DIB section creation/cleanup.
    let pixels = unsafe {
        let hdc: HDC = CreateCompatibleDC(None);
        assert!(!hdc.is_invalid(), "CreateCompatibleDC failed");
        let hbmp: HBITMAP =
            match CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) => b,
                Err(err) => panic!("CreateDIBSection failed: {err}"),
            };
        assert!(!bits.is_null(), "DIB pixel pointer null");
        let prev_bmp = SelectObject(hdc, hbmp.into());

        // Solid opaque white background (BGRA = 0xFF, 0xFF, 0xFF, 0xFF).
        let byte_len = (width as usize) * (height as usize) * 4;
        std::slice::from_raw_parts_mut(bits.cast::<u8>(), byte_len).fill(0xFF);

        let font = CreateFontW(
            42,
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            FONT_CHARSET(0),
            FONT_OUTPUT_PRECISION(0),
            FONT_CLIP_PRECISION(0),
            FONT_QUALITY(0),
            0,
            w!("Segoe UI"),
        );
        let prev_font = SelectObject(hdc, font.into());
        let _ = SetBkMode(hdc, TRANSPARENT);
        let _ = SetTextColor(hdc, windows::Win32::Foundation::COLORREF(0x0010_1010));

        let mut wide: Vec<u16> = label.encode_utf16().collect();
        let mut rect = RECT {
            left: 24,
            top: 32,
            right: width - 24,
            bottom: height - 24,
        };
        let _ = DrawTextW(hdc, &mut wide, &mut rect, DT_LEFT | DT_WORDBREAK);

        let _ = SelectObject(hdc, prev_font);
        let _ = DeleteObject(font.into());

        // Ensure opaque alpha across rendered text pixels for WinRT SoftwareBitmap Premultiplied/BGRA8.
        let raw = std::slice::from_raw_parts_mut(bits.cast::<u8>(), byte_len);
        for px in raw.chunks_exact_mut(4) {
            px[3] = 0xFF;
        }
        let out = raw.to_vec();

        let _ = SelectObject(hdc, prev_bmp);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc);
        out
    };

    CapturedFrame {
        width: width as u32,
        height: height as u32,
        bgra_pixels: pixels,
    }
}

#[test]
fn windows_ocr_recognizes_rendered_text_and_maps_origin() {
    let frame = render_synthetic_text_frame(480, 140, "Submit Order");
    let origin = ScreenPoint { x: 100, y: 200 };
    let lines = match recognize_frame_text(&frame, origin) {
        Ok(lines) => lines,
        Err(err) => panic!("expected OCR success, got error: {err}"),
    };

    let joined: String = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let lower = joined.to_ascii_lowercase();
    assert!(
        lower.contains("submit") && lower.contains("order"),
        "expected OCR to detect 'Submit Order', got: {joined:?}"
    );
    for line in &lines {
        assert!(line.rect.is_valid(), "invalid line rect: {:?}", line.rect);
        assert!(line.rect.left >= 100 && line.rect.right <= 580);
        assert!(line.rect.top >= 200 && line.rect.bottom <= 340);
    }
}

#[test]
fn windows_ocr_shared_frame_and_reused_bitmap_stay_exact() {
    let f1 = Arc::new(render_synthetic_text_frame(480, 140, "Cancel Download"));
    let f2 = Arc::new(render_synthetic_text_frame(480, 140, "Save Settings"));
    let origin = ScreenPoint { x: 10, y: 20 };

    let l1 = match recognize_frame_text_shared(&f1, origin) {
        Ok(lines) => lines,
        Err(err) => panic!("shared OCR #1 failed: {err}"),
    };
    let l2 = match recognize_frame_text_shared(&f2, origin) {
        Ok(lines) => lines,
        Err(err) => panic!("shared OCR #2 failed: {err}"),
    };

    let t1 = l1
        .iter()
        .map(|l| l.text.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    let t2 = l2
        .iter()
        .map(|l| l.text.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        t1.contains("cancel") && t1.contains("download"),
        "got: {t1:?}"
    );
    assert!(
        t2.contains("save") && t2.contains("settings"),
        "got: {t2:?}"
    );
}
