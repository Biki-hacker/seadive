//! Native WinRT WIC JPEG encoding (`Windows.Graphics.Imaging.BitmapEncoder`) with zero extra crates.

use seadive_core::{CapturedFrame, DesktopError};
use windows::Foundation::{PropertyType, PropertyValue};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapEncoder, BitmapPixelFormat, BitmapPropertySet, BitmapTypedValue,
};
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::HSTRING;

struct RoInitGuard(bool);

impl RoInitGuard {
    fn enter() -> Result<Self, DesktopError> {
        // SAFETY: Initializes WinRT MTA on the calling worker thread; tolerates existing apartment.
        match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            Ok(()) => Ok(Self(true)),
            Err(err) if err.code() == RPC_E_CHANGED_MODE => Ok(Self(false)),
            Err(err) => Err(DesktopError::PlatformError {
                operation: "RoInitialize",
                detail: err.message(),
            }),
        }
    }
}

impl Drop for RoInitGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Paired with `RoInitialize` when this guard owns initialization.
            unsafe {
                RoUninitialize();
            }
        }
    }
}

fn img_err(operation: &'static str, err: windows::core::Error) -> DesktopError {
    DesktopError::PlatformError {
        operation,
        detail: err.to_string(),
    }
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

    let _ro = RoInitGuard::enter()?;
    let stream = InMemoryRandomAccessStream::new()
        .map_err(|e| img_err("InMemoryRandomAccessStream::new", e))?;

    let options = BitmapPropertySet::new().map_err(|e| img_err("BitmapPropertySet::new", e))?;
    let clamped_q = if quality.is_finite() {
        quality.clamp(0.10, 1.0)
    } else {
        0.80
    };
    let val = PropertyValue::CreateSingle(clamped_q)
        .map_err(|e| img_err("PropertyValue::CreateSingle", e))?;
    let typed = BitmapTypedValue::Create(&val, PropertyType::Single)
        .map_err(|e| img_err("BitmapTypedValue::Create", e))?;
    options
        .Insert(&HSTRING::from("ImageQuality"), &typed)
        .map_err(|e| img_err("BitmapPropertySet::Insert", e))?;

    let encoder_id =
        BitmapEncoder::JpegEncoderId().map_err(|e| img_err("BitmapEncoder::JpegEncoderId", e))?;
    let encoder = BitmapEncoder::CreateWithEncodingOptionsAsync(encoder_id, &stream, &options)
        .map_err(|e| img_err("BitmapEncoder::CreateWithEncodingOptionsAsync", e))?
        .join()
        .map_err(|e| img_err("BitmapEncoder create join", e))?;

    encoder
        .SetPixelData(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Ignore,
            frame.width,
            frame.height,
            96.0,
            96.0,
            &frame.bgra_pixels,
        )
        .map_err(|e| img_err("BitmapEncoder::SetPixelData", e))?;

    encoder
        .FlushAsync()
        .map_err(|e| img_err("BitmapEncoder::FlushAsync", e))?
        .join()
        .map_err(|e| img_err("BitmapEncoder flush join", e))?;

    let size_u64 = stream.Size().map_err(|e| img_err("stream.Size", e))?;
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

    let input = stream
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
    }
}
