//! Native WinRT WIC JPEG encoding (`Windows.Graphics.Imaging.BitmapEncoder`) with zero extra crates.
//!
//! Runs on a dedicated persistent WinRT MTA worker thread so `windows-rs` `FactoryCache`
//! activation factories stay valid for the process lifetime (never calling `RoUninitialize()`).

use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use seadive_core::{CapturedFrame, DesktopError};
use windows::Foundation::{PropertyType, PropertyValue};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapEncoder, BitmapPixelFormat, BitmapPropertySet, BitmapTypedValue,
};
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{GUID, HSTRING};

use crate::cpu::pin_current_thread_to_p_cores;

const WIC_CALL_TIMEOUT: Duration = Duration::from_secs(10);

struct EncodeRequest {
    width: u32,
    height: u32,
    bgra_pixels: Vec<u8>,
    quality: f32,
    reply: mpsc::SyncSender<Result<Vec<u8>, DesktopError>>,
}

struct CachedWicResources {
    stream: InMemoryRandomAccessStream,
    encoder_id: GUID,
    options: BitmapPropertySet,
    cached_quality_bits: Option<u32>,
}

static WIC_WORKER: OnceLock<Result<mpsc::SyncSender<EncodeRequest>, String>> = OnceLock::new();

fn img_err(operation: &'static str, err: windows::core::Error) -> DesktopError {
    DesktopError::PlatformError {
        operation,
        detail: err.to_string(),
    }
}

fn wic_worker() -> Result<&'static mpsc::SyncSender<EncodeRequest>, DesktopError> {
    let entry = WIC_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<EncodeRequest>(8);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let spawn_res = std::thread::Builder::new()
            .name("seadive-wic".to_string())
            .spawn(move || {
                pin_current_thread_to_p_cores(false);
                // SAFETY: Initializes WinRT MTA once for this dedicated worker thread.
                let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
                if let Err(err) = init
                    && err.code() != RPC_E_CHANGED_MODE
                {
                    let _ = init_tx.send(Err(format!("RoInitialize failed: {err}")));
                    return;
                }
                let _ = init_tx.send(Ok(()));

                let mut resources: Option<CachedWicResources> = None;
                while let Ok(req) = rx.recv() {
                    let result = encode_on_worker(
                        &mut resources,
                        req.width,
                        req.height,
                        &req.bgra_pixels,
                        req.quality,
                    );
                    if result.is_err() {
                        resources = None;
                    }
                    let _ = req.reply.send(result);
                }
            });

        if let Err(err) = spawn_res {
            return Err(format!("failed to spawn seadive-wic worker: {err}"));
        }
        match init_rx.recv() {
            Ok(Ok(())) => Ok(tx),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("seadive-wic worker exited before initialization".to_string()),
        }
    });

    entry.as_ref().map_err(|msg| DesktopError::PlatformError {
        operation: "wic_worker",
        detail: msg.clone(),
    })
}

fn encode_on_worker(
    cached: &mut Option<CachedWicResources>,
    width: u32,
    height: u32,
    bgra_pixels: &[u8],
    quality: f32,
) -> Result<Vec<u8>, DesktopError> {
    let clamped_q = if quality.is_finite() {
        quality.clamp(0.10, 1.0)
    } else {
        0.80
    };
    let q_bits = clamped_q.to_bits();

    let res = match cached {
        Some(res) => res,
        None => {
            let stream = InMemoryRandomAccessStream::new()
                .map_err(|e| img_err("InMemoryRandomAccessStream::new", e))?;
            let encoder_id = BitmapEncoder::JpegEncoderId()
                .map_err(|e| img_err("BitmapEncoder::JpegEncoderId", e))?;
            let options =
                BitmapPropertySet::new().map_err(|e| img_err("BitmapPropertySet::new", e))?;
            cached.insert(CachedWicResources {
                stream,
                encoder_id,
                options,
                cached_quality_bits: None,
            })
        }
    };

    res.stream
        .SetSize(0)
        .map_err(|e| img_err("stream.SetSize(0)", e))?;
    res.stream
        .Seek(0)
        .map_err(|e| img_err("stream.Seek(0)", e))?;

    if res.cached_quality_bits != Some(q_bits) {
        let val = PropertyValue::CreateSingle(clamped_q)
            .map_err(|e| img_err("PropertyValue::CreateSingle", e))?;
        let typed = BitmapTypedValue::Create(&val, PropertyType::Single)
            .map_err(|e| img_err("BitmapTypedValue::Create", e))?;
        res.options
            .Insert(&HSTRING::from("ImageQuality"), &typed)
            .map_err(|e| img_err("BitmapPropertySet::Insert", e))?;
        res.cached_quality_bits = Some(q_bits);
    }

    let encoder =
        BitmapEncoder::CreateWithEncodingOptionsAsync(res.encoder_id, &res.stream, &res.options)
            .map_err(|e| img_err("BitmapEncoder::CreateWithEncodingOptionsAsync", e))?
            .join()
            .map_err(|e| img_err("BitmapEncoder create join", e))?;

    encoder
        .SetPixelData(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Ignore,
            width,
            height,
            96.0,
            96.0,
            bgra_pixels,
        )
        .map_err(|e| img_err("BitmapEncoder::SetPixelData", e))?;

    encoder
        .FlushAsync()
        .map_err(|e| img_err("BitmapEncoder::FlushAsync", e))?
        .join()
        .map_err(|e| img_err("BitmapEncoder flush join", e))?;

    let size_u64 = res.stream.Size().map_err(|e| img_err("stream.Size", e))?;
    let size = u32::try_from(size_u64).map_err(|_| DesktopError::PlatformError {
        operation: "encode_frame_jpeg_bytes",
        detail: format!("encoded JPEG exceeded 4 GiB ({size_u64} bytes)"),
    })?;
    if size == 0 {
        return Err(DesktopError::PlatformError {
            operation: "encode_frame_jpeg_bytes",
            detail: "JPEG encoder produced empty output".to_string(),
        });
    }

    let input = res
        .stream
        .GetInputStreamAt(0)
        .map_err(|e| img_err("stream.GetInputStreamAt", e))?;
    let reader = DataReader::CreateDataReader(&input)
        .map_err(|e| img_err("DataReader::CreateDataReader", e))?;
    let loaded = reader
        .LoadAsync(size)
        .map_err(|e| img_err("DataReader::LoadAsync", e))?
        .join()
        .map_err(|e| img_err("DataReader load join", e))?;
    let mut out = vec![0u8; loaded as usize];
    reader
        .ReadBytes(&mut out)
        .map_err(|e| img_err("DataReader::ReadBytes", e))?;
    let _ = reader.Close();
    Ok(out)
}

/// Encodes a BGRA8 [`CapturedFrame`] into JPEG bytes using Windows' built-in WIC encoder.
/// `quality` is clamped to `0.10..=1.0` (e.g. `0.80` for crisp UI text at ~3x smaller size than PNG).
pub fn encode_frame_jpeg_bytes(
    frame: &CapturedFrame,
    quality: f32,
) -> Result<Vec<u8>, DesktopError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(DesktopError::PlatformError {
            operation: "encode_frame_jpeg_bytes",
            detail: "cannot encode empty frame".to_string(),
        });
    }
    let expected =
        CapturedFrame::checked_expected_len(frame.width, frame.height).ok_or_else(|| {
            DesktopError::PlatformError {
                operation: "encode_frame_jpeg_bytes",
                detail: format!(
                    "frame {}x{} overflows buffer size",
                    frame.width, frame.height
                ),
            }
        })?;
    if frame.bgra_pixels.len() != expected {
        return Err(DesktopError::PlatformError {
            operation: "encode_frame_jpeg_bytes",
            detail: format!(
                "frame buffer length {} does not match {}x{} ({expected} bytes)",
                frame.bgra_pixels.len(),
                frame.width,
                frame.height
            ),
        });
    }

    let tx = wic_worker()?;
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    tx.try_send(EncodeRequest {
        width: frame.width,
        height: frame.height,
        bgra_pixels: frame.bgra_pixels.clone(),
        quality,
        reply: reply_tx,
    })
    .map_err(|_| DesktopError::PlatformError {
        operation: "encode_frame_jpeg_bytes",
        detail: "WIC worker queue is full or unavailable".to_string(),
    })?;

    reply_rx
        .recv_timeout(WIC_CALL_TIMEOUT)
        .map_err(|_| DesktopError::PlatformError {
            operation: "encode_frame_jpeg_bytes",
            detail: "WIC worker timed out".to_string(),
        })?
}

#[cfg(test)]
mod tests {
    use super::encode_frame_jpeg_bytes;
    use seadive_core::CapturedFrame;

    #[test]
    fn encodes_bgra_frame_to_valid_jpeg_header() {
        let mut pixels = vec![240u8; 64 * 48 * 4];
        for y in 12..36 {
            for x in 16..48 {
                let idx = (y * 64 + x) * 4;
                pixels[idx] = 20;
                pixels[idx + 1] = 100;
                pixels[idx + 2] = 220;
            }
        }
        let frame = CapturedFrame {
            width: 64,
            height: 48,
            bgra_pixels: pixels,
        };
        let jpg = match encode_frame_jpeg_bytes(&frame, 0.80) {
            Ok(b) => b,
            Err(err) => panic!("JPEG encode failed: {err}"),
        };
        assert!(jpg.len() > 200);
        // JPEG SOI marker: FF D8 FF
        assert_eq!(&jpg[..3], &[0xFF, 0xD8, 0xFF]);

        // Second encode exercises reused stream + cached quality property set.
        let jpg2 = match encode_frame_jpeg_bytes(&frame, 0.68) {
            Ok(b) => b,
            Err(err) => panic!("second JPEG encode failed: {err}"),
        };
        assert!(jpg2.len() > 200);
        assert_eq!(&jpg2[..3], &[0xFF, 0xD8, 0xFF]);
    }
}
