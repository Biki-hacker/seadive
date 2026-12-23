//! Built-in Windows OCR (`Windows.Media.Ocr`) via a persistent WinRT MTA worker thread.

use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use seadive_core::{CapturedFrame, DesktopError, Rect, ScreenPoint};
use windows::Graphics::Imaging::{BitmapBufferAccessMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::WinRT::{IMemoryBufferByteAccess, RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::Interface;

use crate::cpu::pin_current_thread_to_p_cores;

/// Single recognized text line and its physical screen-space bounding box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OcrLineResult {
    pub text: String,
    pub rect: Rect,
}

enum OcrPixels {
    Owned(Vec<u8>),
    Shared(Arc<CapturedFrame>),
}

impl OcrPixels {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Owned(v) => v.as_slice(),
            Self::Shared(frame) => frame.bgra_pixels.as_slice(),
        }
    }
}

struct OcrRequest {
    bgra_pixels: OcrPixels,
    width: u32,
    height: u32,
    region: Option<Rect>,
    origin: ScreenPoint,
    reply: mpsc::SyncSender<Result<Vec<OcrLineResult>, DesktopError>>,
}

// Keep one persistent WinRT MTA thread alive for the process lifetime so `FactoryCache`
// activation factories in `windows-rs` stay valid across OCR calls.
static OCR_WORKER: OnceLock<Result<mpsc::SyncSender<OcrRequest>, String>> = OnceLock::new();

fn ocr_worker() -> Result<&'static mpsc::SyncSender<OcrRequest>, DesktopError> {
    let entry = OCR_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<OcrRequest>(8);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let spawn_res = std::thread::Builder::new()
            .name("seadive-ocr".to_string())
            .spawn(move || {
                pin_current_thread_to_p_cores(false);
                // SAFETY: Initializes WinRT MTA once for this dedicated OCR thread.
                let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
                if let Err(err) = init
                    && err.code() != RPC_E_CHANGED_MODE
                {
                    let _ = init_tx.send(Err(format!("RoInitialize failed: {err}")));
                    return;
                }
                let _ = init_tx.send(Ok(()));

                let mut cached_engine: Option<OcrEngine> = None;
                let mut cached_bitmaps: Vec<(i32, i32, SoftwareBitmap)> = Vec::with_capacity(4);
                let mut max_dim: u32 = 2600;
                while let Ok(req) = rx.recv() {
                    let engine = match &cached_engine {
                        Some(engine) => engine,
                        None => match OcrEngine::TryCreateFromUserProfileLanguages() {
                            Ok(eng) => {
                                max_dim = OcrEngine::MaxImageDimension().unwrap_or(2600);
                                cached_engine.insert(eng)
                            }
                            Err(err) => {
                                let _ = req.reply.send(Err(DesktopError::PlatformError {
                                    operation: "OcrEngine::TryCreateFromUserProfileLanguages",
                                    detail: err.to_string(),
                                }));
                                continue;
                            }
                        },
                    };
                    let result = run_ocr_on_worker(engine, max_dim, &mut cached_bitmaps, &req);
                    if result.is_err() {
                        cached_bitmaps.clear();
                    }
                    let _ = req.reply.send(result);
                }
            });

        if let Err(err) = spawn_res {
            return Err(format!("failed to spawn seadive-ocr worker: {err}"));
        }
        match init_rx.recv() {
            Ok(Ok(())) => Ok(tx),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("seadive-ocr worker exited before initialization".to_string()),
        }
    });

    entry
        .as_ref()
        .map_err(|detail| DesktopError::PlatformError {
            operation: "seadive-ocr",
            detail: detail.clone(),
        })
}

fn ocr_err(operation: &'static str, err: windows::core::Error) -> DesktopError {
    DesktopError::PlatformError {
        operation,
        detail: err.to_string(),
    }
}

fn run_ocr_on_worker(
    engine: &OcrEngine,
    max_dim: u32,
    cached_bitmaps: &mut Vec<(i32, i32, SoftwareBitmap)>,
    req: &OcrRequest,
) -> Result<Vec<OcrLineResult>, DesktopError> {
    let bgra_pixels = req.bgra_pixels.as_slice();
    let width = req.width;
    let height = req.height;
    let region = req.region;
    let origin = req.origin;
    let owned_crop;
    let (src_pixels, src_w, src_h, effective_origin) = if let Some(r) = region {
        let x0 = r.left.max(0).min(width as i32) as u32;
        let y0 = r.top.max(0).min(height as i32) as u32;
        let x1 = r.right.max(0).min(width as i32) as u32;
        let y1 = r.bottom.max(0).min(height as i32) as u32;
        if x1 <= x0 || y1 <= y0 {
            return Ok(Vec::new());
        }
        let cw = x1 - x0;
        let ch = y1 - y0;
        let src_stride = (width as usize) * 4;
        let crop_stride = (cw as usize) * 4;
        let mut buf = Vec::with_capacity(crop_stride * (ch as usize));
        for y in y0..y1 {
            let off = (y as usize) * src_stride + (x0 as usize) * 4;
            buf.extend_from_slice(&bgra_pixels[off..off + crop_stride]);
        }
        owned_crop = buf;
        (
            owned_crop.as_slice(),
            cw,
            ch,
            ScreenPoint {
                x: origin.x.saturating_add(x0 as i32),
                y: origin.y.saturating_add(y0 as i32),
            },
        )
    } else {
        (bgra_pixels, width, height, origin)
    };

    let longest = src_w.max(src_h);
    let owned_scaled;
    let (pixels, ocr_width, ocr_height, scale) = if max_dim > 0 && longest > max_dim {
        let (scaled, sw, sh, s) = downscale_for_ocr(src_pixels, src_w, src_h, max_dim);
        owned_scaled = scaled;
        (owned_scaled.as_slice(), sw, sh, s)
    } else {
        (src_pixels, src_w, src_h, 1u32)
    };

    let w_i32 = i32::try_from(ocr_width).map_err(|_| DesktopError::PlatformError {
        operation: "recognize_frame_text",
        detail: format!("width {ocr_width} exceeds i32::MAX"),
    })?;
    let h_i32 = i32::try_from(ocr_height).map_err(|_| DesktopError::PlatformError {
        operation: "recognize_frame_text",
        detail: format!("height {ocr_height} exceeds i32::MAX"),
    })?;

    let pos = if let Some(idx) = cached_bitmaps
        .iter()
        .position(|(cw, ch, _)| *cw == w_i32 && *ch == h_i32)
    {
        if idx + 1 != cached_bitmaps.len() {
            let item = cached_bitmaps.remove(idx);
            cached_bitmaps.push(item);
        }
        cached_bitmaps.len() - 1
    } else {
        if cached_bitmaps.len() >= 4 {
            cached_bitmaps.remove(0);
        }
        let created = SoftwareBitmap::Create(BitmapPixelFormat::Bgra8, w_i32, h_i32)
            .map_err(|e| ocr_err("SoftwareBitmap::Create", e))?;
        cached_bitmaps.push((w_i32, h_i32, created));
        cached_bitmaps.len() - 1
    };
    let bitmap = &cached_bitmaps
        .get(pos)
        .ok_or_else(|| DesktopError::PlatformError {
            operation: "recognize_frame_text",
            detail: "cached SoftwareBitmap missing".to_string(),
        })?
        .2;
    {
        let locked = bitmap
            .LockBuffer(BitmapBufferAccessMode::Write)
            .map_err(|e| ocr_err("SoftwareBitmap::LockBuffer", e))?;
        let plane = locked
            .GetPlaneDescription(0)
            .map_err(|e| ocr_err("BitmapBuffer::GetPlaneDescription", e))?;
        let mem_ref = locked
            .CreateReference()
            .map_err(|e| ocr_err("BitmapBuffer::CreateReference", e))?;
        let byte_access: IMemoryBufferByteAccess = mem_ref
            .cast()
            .map_err(|e| ocr_err("IMemoryBufferByteAccess::cast", e))?;
        let mut dst_ptr: *mut u8 = std::ptr::null_mut();
        let mut capacity = 0u32;
        let row_bytes =
            (w_i32 as usize)
                .checked_mul(4)
                .ok_or_else(|| DesktopError::PlatformError {
                    operation: "recognize_frame_text",
                    detail: "OCR row byte width overflow".to_string(),
                })?;
        let height_usize = h_i32 as usize;
        let start_idx =
            usize::try_from(plane.StartIndex).map_err(|_| DesktopError::PlatformError {
                operation: "recognize_frame_text",
                detail: format!(
                    "negative BitmapPlaneDescription.StartIndex {}",
                    plane.StartIndex
                ),
            })?;
        let stride = usize::try_from(plane.Stride).map_err(|_| DesktopError::PlatformError {
            operation: "recognize_frame_text",
            detail: format!("negative BitmapPlaneDescription.Stride {}", plane.Stride),
        })?;
        let required_end = if height_usize == 0 {
            start_idx
        } else {
            stride
                .checked_mul(height_usize - 1)
                .and_then(|s| s.checked_add(row_bytes))
                .and_then(|s| s.checked_add(start_idx))
                .ok_or_else(|| DesktopError::PlatformError {
                    operation: "recognize_frame_text",
                    detail: "SoftwareBitmap plane extent overflow".to_string(),
                })?
        };
        if stride < row_bytes {
            return Err(DesktopError::PlatformError {
                operation: "recognize_frame_text",
                detail: format!(
                    "SoftwareBitmap stride {stride} smaller than row bytes {row_bytes}"
                ),
            });
        }
        // SAFETY: Validated `StartIndex`, `Stride >= row_bytes`, and `required_end <= capacity`.
        unsafe {
            byte_access
                .GetBuffer(&mut dst_ptr, &mut capacity)
                .map_err(|e| ocr_err("IMemoryBufferByteAccess::GetBuffer", e))?;
            if dst_ptr.is_null()
                || (capacity as usize) < required_end
                || pixels.len() < height_usize * row_bytes
            {
                return Err(DesktopError::PlatformError {
                    operation: "recognize_frame_text",
                    detail: format!(
                        "SoftwareBitmap buffer too small: cap={capacity} need={required_end} src={}",
                        pixels.len()
                    ),
                });
            }
            if stride == row_bytes {
                std::ptr::copy_nonoverlapping(
                    pixels.as_ptr(),
                    dst_ptr.add(start_idx),
                    height_usize * row_bytes,
                );
            } else {
                for row in 0..height_usize {
                    std::ptr::copy_nonoverlapping(
                        pixels.as_ptr().add(row * row_bytes),
                        dst_ptr.add(start_idx + row * stride),
                        row_bytes,
                    );
                }
            }
        }
    }

    let op = engine
        .RecognizeAsync(bitmap)
        .map_err(|e| ocr_err("OcrEngine::RecognizeAsync", e))?;
    let ocr_result = op
        .join()
        .map_err(|e| ocr_err("IAsyncOperation<OcrResult>::join", e))?;
    let lines = ocr_result
        .Lines()
        .map_err(|e| ocr_err("OcrResult::Lines", e))?;

    let line_count = lines.Size().map_err(|e| ocr_err("IVectorView::Size", e))?;
    let mut out = Vec::with_capacity(line_count as usize);
    let scale_f = scale as f32;

    for i in 0..line_count {
        let Ok(line) = lines.GetAt(i) else {
            continue;
        };
        let text = line
            .Text()
            .map(|h| h.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .to_string();
        if text.is_empty() {
            continue;
        }

        let Ok(words) = line.Words() else {
            continue;
        };
        let Ok(word_count) = words.Size() else {
            continue;
        };

        let mut merged: Option<Rect> = None;
        for j in 0..word_count {
            let Ok(word) = words.GetAt(j) else {
                continue;
            };
            let Ok(b) = word.BoundingRect() else {
                continue;
            };
            let left = effective_origin
                .x
                .saturating_add((b.X * scale_f).floor() as i32);
            let top = effective_origin
                .y
                .saturating_add((b.Y * scale_f).floor() as i32);
            let right = effective_origin
                .x
                .saturating_add(((b.X + b.Width) * scale_f).ceil() as i32);
            let bottom = effective_origin
                .y
                .saturating_add(((b.Y + b.Height) * scale_f).ceil() as i32);
            let word_rect = Rect {
                left,
                top,
                right,
                bottom,
            };
            if !word_rect.is_valid() {
                continue;
            }
            merged = Some(match merged {
                Some(acc) => Rect {
                    left: acc.left.min(word_rect.left),
                    top: acc.top.min(word_rect.top),
                    right: acc.right.max(word_rect.right),
                    bottom: acc.bottom.max(word_rect.bottom),
                },
                None => word_rect,
            });
        }

        if let Some(rect) = merged
            && rect.is_valid()
        {
            out.push(OcrLineResult { text, rect });
        }
    }

    Ok(out)
}

fn downscale_for_ocr(
    bgra_pixels: &[u8],
    width: u32,
    height: u32,
    max_dim: u32,
) -> (Vec<u8>, u32, u32, u32) {
    let longest = width.max(height);
    let scale = longest.div_ceil(max_dim).max(2);
    let out_w = (width / scale).max(1);
    let out_h = (height / scale).max(1);
    let src_stride = (width as usize) * 4;
    let out_stride = (out_w as usize) * 4;
    let mut scaled = vec![0u8; out_stride * (out_h as usize)];

    for (y, dst_row) in scaled.chunks_exact_mut(out_stride).enumerate() {
        let src_y = ((y as u32 * scale) as usize).min(height as usize - 1);
        let row_start = src_y * src_stride;
        for (x, dst_px) in dst_row.chunks_exact_mut(4).enumerate() {
            let src_x = ((x as u32 * scale) as usize).min(width as usize - 1);
            let px = row_start + src_x * 4;
            dst_px.copy_from_slice(&bgra_pixels[px..px + 4]);
        }
    }

    (scaled, out_w, out_h, scale)
}

fn dispatch_ocr_request(
    bgra_pixels: OcrPixels,
    width: u32,
    height: u32,
    region: Option<Rect>,
    origin: ScreenPoint,
) -> Result<Vec<OcrLineResult>, DesktopError> {
    let tx = ocr_worker()?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    match tx.try_send(OcrRequest {
        bgra_pixels,
        width,
        height,
        region,
        origin,
        reply: reply_tx,
    }) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(_)) => {
            return Err(DesktopError::PlatformError {
                operation: "recognize_frame_text",
                detail: "seadive-ocr worker queue is full".to_string(),
            });
        }
        Err(mpsc::TrySendError::Disconnected(_)) => {
            return Err(DesktopError::PlatformError {
                operation: "recognize_frame_text",
                detail: "seadive-ocr worker channel closed".to_string(),
            });
        }
    }

    match reply_rx.recv_timeout(Duration::from_secs(8)) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(DesktopError::PlatformError {
            operation: "recognize_frame_text",
            detail: "seadive-ocr worker timed out".to_string(),
        }),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(DesktopError::PlatformError {
            operation: "recognize_frame_text",
            detail: "seadive-ocr worker dropped response".to_string(),
        }),
    }
}

fn validate_ocr_frame(frame: &CapturedFrame) -> Result<bool, DesktopError> {
    if frame.width == 0 || frame.height == 0 {
        return Ok(false);
    }
    let expected =
        CapturedFrame::checked_expected_len(frame.width, frame.height).ok_or_else(|| {
            DesktopError::PlatformError {
                operation: "recognize_frame_text",
                detail: format!(
                    "frame dimensions {}x{} overflow buffer size",
                    frame.width, frame.height
                ),
            }
        })?;
    if frame.bgra_pixels.len() != expected {
        return Err(DesktopError::PlatformError {
            operation: "recognize_frame_text",
            detail: format!(
                "frame buffer length {} does not match {}x{} ({expected} bytes)",
                frame.bgra_pixels.len(),
                frame.width,
                frame.height
            ),
        });
    }
    Ok(true)
}

/// Runs on-device Windows OCR over a shared immutable `Arc<CapturedFrame>` without cloning pixels,
/// downscaling cleanly on the MTA worker if dimensions exceed `OcrEngine::MaxImageDimension`.
pub fn recognize_frame_text_shared(
    frame: &Arc<CapturedFrame>,
    origin: ScreenPoint,
) -> Result<Vec<OcrLineResult>, DesktopError> {
    if !validate_ocr_frame(frame)? {
        return Ok(Vec::new());
    }
    dispatch_ocr_request(
        OcrPixels::Shared(Arc::clone(frame)),
        frame.width,
        frame.height,
        None,
        origin,
    )
}

/// Runs on-device Windows OCR only inside `region` (frame-local coordinates), mapping word bounds
/// back to physical screen coordinates anchored at `origin`.
pub fn recognize_frame_region_shared(
    frame: &Arc<CapturedFrame>,
    region: Rect,
    origin: ScreenPoint,
) -> Result<Vec<OcrLineResult>, DesktopError> {
    if !validate_ocr_frame(frame)? || !region.is_valid() {
        return Ok(Vec::new());
    }
    dispatch_ocr_request(
        OcrPixels::Shared(Arc::clone(frame)),
        frame.width,
        frame.height,
        Some(region),
        origin,
    )
}

/// Runs on-device Windows OCR over `frame` and maps word bounds into screen coordinates
/// anchored at `origin`.
pub fn recognize_frame_text(
    frame: &CapturedFrame,
    origin: ScreenPoint,
) -> Result<Vec<OcrLineResult>, DesktopError> {
    if !validate_ocr_frame(frame)? {
        return Ok(Vec::new());
    }
    dispatch_ocr_request(
        OcrPixels::Owned(frame.bgra_pixels.clone()),
        frame.width,
        frame.height,
        None,
        origin,
    )
}
