//! CPU-only Set-of-Marks (SoM) fusion, badge overlay rendering, and optional
//! `OmniParser-icon_detect` INT8 ONNX inference (`#![forbid(unsafe_code)]`).

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ndarray::ArrayViewD;
use ort::inputs;
use ort::session::Session;
use ort::value::TensorRef;
use reqwest::header::CONTENT_ENCODING;
use seadive_core::{CapturedFrame, Rect, ScreenPoint, default_config_path};
use seadive_runtime::CancelToken;
use seadive_safety::redact_secrets;
use serde::{Deserialize, Serialize};

use crate::context::{CompactContext, CompactElement, CompactSomMark};
use crate::error::IntelligenceError;
use crate::stt::{load_cpu_session_file, ort_cpu_environment, ort_err};

/// Canonical Hugging Face URL for `onnx-community/OmniParser-icon_detect` (`model_int8.onnx`).
pub const ICON_DETECT_MODEL_DOWNLOAD_URL: &str = "https://huggingface.co/onnx-community/OmniParser-icon_detect/resolve/main/onnx/model_int8.onnx";

/// Subdirectory under `<data_dir>/models/` storing the optional icon detector ONNX weights.
pub const ICON_DETECT_MODEL_DIR_NAME: &str = "icon-detect";

/// Canonical filename for the quantized icon detector ONNX model.
pub const ICON_DETECT_MODEL_FILENAME: &str = "model_int8.onnx";

/// Minimum plausible byte size for a valid `model_int8.onnx` download (~3.08 MiB real).
pub const ICON_DETECT_MIN_BYTES: u64 = 100_000;

/// Returns `true` when `path` is a regular file meeting at least `min_bytes`.
#[must_use]
pub fn is_valid_model_file(path: &Path, min_bytes: u64) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() >= min_bytes)
}

const DOWNLOAD_MAX_ATTEMPTS: u32 = 3;
const DOWNLOAD_HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_CHUNK_TIMEOUT: Duration = Duration::from_secs(60);

/// Retries `fs::rename` briefly to ride out transient Windows Defender/indexer locks on new models.
pub(crate) fn rename_with_retry(src: &Path, dst: &Path) -> std::io::Result<()> {
    let mut last_err = None;
    for delay_ms in [0_u64, 100, 200, 400, 800, 1_000] {
        if delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let retryable = err.kind() == std::io::ErrorKind::PermissionDenied
                    || matches!(err.raw_os_error(), Some(5 | 32 | 33));
                last_err = Some(err);
                if !retryable {
                    break;
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

/// Default maximum SoM tags embedded on a frame/context to preserve token economy.
pub const DEFAULT_MAX_SOM_MARKS: usize = 64;

const YOLO_INPUT_DIM: usize = 640;
const DEFAULT_CONF_THRESHOLD: f32 = 0.35;
const DEFAULT_NMS_IOU_THRESHOLD: f32 = 0.45;
const FUSION_DEDUP_IOU_THRESHOLD: f64 = 0.55;
const MAX_UIA_CONTAINER_AREA_PX: i64 = 160_000;

/// Input OCR line supplied to SoM fusion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SomTextRegion {
    pub text: String,
    pub rect: Rect,
}

/// Visual layout region segmented from pixels and UIA structure (header, sidebar, content, modal).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiSection {
    pub id: usize,
    pub kind: String,
    pub label: String,
    pub rect: Rect,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mark_ids: Vec<usize>,
}

/// Raw icon detection candidate prior to SoM fusion.
#[derive(Debug, Clone, PartialEq)]
pub struct IconCandidate {
    pub rect: Rect,
    pub confidence: f32,
}

/// Letterbox transform metadata between source BGRA frames and `640x640` detector space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LetterboxSpec {
    pub src_width: u32,
    pub src_height: u32,
    pub scale: f32,
    pub pad_x: f32,
    pub pad_y: f32,
}

/// Loaded CPU-only `OmniParser-icon_detect` ONNX session.
pub struct IconDetectSession {
    session: Session,
}

/// Returns the canonical model asset file path `<models_dir>/<subdir>/<filename>`.
#[must_use]
pub(crate) fn default_model_asset_path(
    data_dir: Option<&Path>,
    subdir: &str,
    filename: &str,
) -> PathBuf {
    if let Some(dir) = data_dir {
        return dir.join("models").join(subdir).join(filename);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(local)
            .join("Seadive")
            .join("models")
            .join(subdir)
            .join(filename);
    }
    if let Some(cfg_path) = default_config_path()
        && let Some(parent) = cfg_path.parent()
    {
        return parent.join("models").join(subdir).join(filename);
    }
    PathBuf::from("models").join(subdir).join(filename)
}

/// Resolves a model file path (`env_var` -> `<data_dir>` -> `%LOCALAPPDATA%\Seadive`).
#[must_use]
pub(crate) fn resolve_model_asset_path(
    env_var: &str,
    data_dir: Option<&Path>,
    subdir: &str,
    filename: &str,
) -> PathBuf {
    if let Some(override_path) = std::env::var_os(env_var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return override_path;
    }
    if let Some(dir) = data_dir {
        let candidate = default_model_asset_path(Some(dir), subdir, filename);
        if candidate.is_file() {
            return candidate;
        }
    }
    let default_path = default_model_asset_path(None, subdir, filename);
    if default_path.is_file() {
        return default_path;
    }
    default_model_asset_path(data_dir, subdir, filename)
}

/// Returns the default local file path for `model_int8.onnx`.
#[must_use]
pub fn default_icon_detect_model_path(data_dir: Option<&Path>) -> PathBuf {
    default_model_asset_path(
        data_dir,
        ICON_DETECT_MODEL_DIR_NAME,
        ICON_DETECT_MODEL_FILENAME,
    )
}

/// Resolves the active icon detector ONNX path (`SEADIVE_ICON_DETECT_MODEL` -> `data_dir` -> default).
#[must_use]
pub fn resolve_icon_detect_model_path(data_dir: Option<&Path>) -> PathBuf {
    resolve_model_asset_path(
        "SEADIVE_ICON_DETECT_MODEL",
        data_dir,
        ICON_DETECT_MODEL_DIR_NAME,
        ICON_DETECT_MODEL_FILENAME,
    )
}

/// Downloads `url` to `part_path` with retries, per-chunk idle timeout, and length verification.
pub(crate) async fn download_file_verified(
    url: &str,
    part_path: &Path,
    min_bytes: u64,
    label: &str,
    cancel: &CancelToken,
) -> Result<u64, IntelligenceError> {
    let client = crate::catalog::download_http_client()?;
    let mut last_err: Option<IntelligenceError> = None;

    for attempt in 1..=DOWNLOAD_MAX_ATTEMPTS {
        if cancel.is_cancelled() {
            return Err(IntelligenceError::Cancelled);
        }
        if attempt > 1 {
            let backoff = Duration::from_millis(500 * u64::from(attempt - 1));
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(IntelligenceError::Cancelled),
                () = tokio::time::sleep(backoff) => {}
            }
        }

        let _ = fs::remove_file(part_path);
        let resp = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(IntelligenceError::Cancelled),
            res = tokio::time::timeout(DOWNLOAD_HEADER_TIMEOUT, client.get(url).send()) => {
                match res {
                    Ok(Ok(r)) => r,
                    Ok(Err(err)) => {
                        last_err = Some(IntelligenceError::ProviderUnavailable {
                            detail: format!("failed fetching {label} from {url}: {err}"),
                        });
                        continue;
                    }
                    Err(_) => {
                        last_err = Some(IntelligenceError::ProviderUnavailable {
                            detail: format!("timed out connecting to {url} for {label}"),
                        });
                        continue;
                    }
                }
            }
        };

        let status = resp.status();
        if !status.is_success() {
            let err = IntelligenceError::HttpStatus {
                status: status.as_u16(),
                detail: format!("failed downloading {label} from {url}"),
            };
            if is_retryable_status(status.as_u16()) && attempt < DOWNLOAD_MAX_ATTEMPTS {
                last_err = Some(err);
                continue;
            }
            return Err(err);
        }

        // Only enforce Content-Length when the server did not apply transport content encoding.
        let expected_len = resp
            .headers()
            .get(CONTENT_ENCODING)
            .is_none()
            .then(|| resp.content_length())
            .flatten();

        let mut file =
            File::create(part_path).map_err(|err| IntelligenceError::ProviderUnavailable {
                detail: format!("failed creating `{}`: {err}", part_path.display()),
            })?;

        let mut total_bytes: u64 = 0;
        let mut resp = resp;
        let mut stream_err: Option<IntelligenceError> = None;
        loop {
            let chunk_res = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(IntelligenceError::Cancelled),
                res = tokio::time::timeout(DOWNLOAD_CHUNK_TIMEOUT, resp.chunk()) => res,
            };
            match chunk_res {
                Ok(Ok(Some(chunk))) => {
                    if let Err(err) = file.write_all(&chunk) {
                        return Err(IntelligenceError::ProviderUnavailable {
                            detail: format!("failed writing {label} chunk: {err}"),
                        });
                    }
                    total_bytes = total_bytes.saturating_add(chunk.len() as u64);
                }
                Ok(Ok(None)) => break,
                Ok(Err(err)) => {
                    stream_err = Some(IntelligenceError::ProviderUnavailable {
                        detail: format!("error streaming {label} download: {err}"),
                    });
                    break;
                }
                Err(_) => {
                    stream_err = Some(IntelligenceError::ProviderUnavailable {
                        detail: format!("stalled downloading {label} from {url}"),
                    });
                    break;
                }
            }
        }
        if let Err(err) = file.flush() {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: format!("failed flushing {label} file: {err}"),
            });
        }
        drop(file);

        if let Some(err) = stream_err {
            let _ = fs::remove_file(part_path);
            last_err = Some(err);
            continue;
        }
        if let Some(expected) = expected_len
            && total_bytes != expected
        {
            let _ = fs::remove_file(part_path);
            last_err = Some(IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "incomplete {label} download (received {total_bytes} of {expected} bytes)"
                ),
            });
            continue;
        }
        if total_bytes < min_bytes {
            let _ = fs::remove_file(part_path);
            last_err = Some(IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "downloaded {label} file unexpectedly small ({total_bytes} bytes, need >= {min_bytes})"
                ),
            });
            continue;
        }
        return Ok(total_bytes);
    }

    Err(
        last_err.unwrap_or_else(|| IntelligenceError::ProviderUnavailable {
            detail: format!("failed downloading {label} from {url}"),
        }),
    )
}

/// Streams a remote model file into `dest_path` atomically if missing or undersized.
pub(crate) async fn download_binary_asset(
    url: &str,
    dest_path: &Path,
    min_bytes: u64,
    label: &str,
    cancel: &CancelToken,
) -> Result<PathBuf, IntelligenceError> {
    download_binary_asset_verified(url, dest_path, min_bytes, None, label, cancel).await
}

/// Streams a remote model file into `dest_path` atomically, verifying `expected_sha256` when given.
pub(crate) async fn download_binary_asset_verified(
    url: &str,
    dest_path: &Path,
    min_bytes: u64,
    expected_sha256: Option<&str>,
    label: &str,
    cancel: &CancelToken,
) -> Result<PathBuf, IntelligenceError> {
    if cancel.is_cancelled() {
        return Err(IntelligenceError::Cancelled);
    }
    if is_valid_model_file(dest_path, min_bytes) {
        let hash_ok = match expected_sha256 {
            Some(expected) => fs::read(dest_path).ok().is_some_and(|bytes| {
                seadive_core::sha256_hex(&bytes).eq_ignore_ascii_case(expected)
            }),
            None => true,
        };
        if hash_ok {
            return Ok(dest_path.to_path_buf());
        }
    }
    if dest_path.is_file() {
        let _ = fs::remove_file(dest_path);
    }

    let parent = dest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| IntelligenceError::ProviderUnavailable {
        detail: format!(
            "failed to create {label} directory `{}`: {err}",
            parent.display()
        ),
    })?;

    let filename = dest_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("asset.bin");
    static ASSET_DL_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = ASSET_DL_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part_path = parent.join(format!("{filename}.{}.{seq}.part", std::process::id()));
    struct PartCleanup(PathBuf);
    impl Drop for PartCleanup {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let _cleanup = PartCleanup(part_path.clone());

    let _total_bytes = download_file_verified(url, &part_path, min_bytes, label, cancel).await?;
    if let Some(expected) = expected_sha256 {
        let bytes = fs::read(&part_path).map_err(|err| IntelligenceError::ProviderUnavailable {
            detail: format!("failed reading downloaded {label} for SHA-256 verification: {err}"),
        })?;
        let actual = seadive_core::sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: format!("{label} SHA-256 mismatch (expected {expected}, got {actual})"),
            });
        }
    }

    // Atomic backup-swap so an existing valid asset survives if rename fails.
    let backup_path = dest_path.exists().then(|| {
        let bak = parent.join(format!("{filename}.{}.{seq}.bak", std::process::id()));
        let _ = fs::remove_file(&bak);
        bak
    });
    if let Some(ref bak) = backup_path {
        rename_with_retry(dest_path, bak).map_err(|err| {
            IntelligenceError::ProviderUnavailable {
                detail: format!("failed backing up `{}`: {err}", dest_path.display()),
            }
        })?;
    }
    if let Err(err) = rename_with_retry(&part_path, dest_path) {
        if let Some(ref bak) = backup_path {
            let _ = rename_with_retry(bak, dest_path);
        }
        return Err(IntelligenceError::ProviderUnavailable {
            detail: format!("failed finalizing `{}`: {err}", dest_path.display()),
        });
    }
    if let Some(bak) = backup_path {
        let _ = fs::remove_file(&bak);
    }

    Ok(dest_path.to_path_buf())
}

/// Downloads `model_int8.onnx` to `dest_path` atomically if missing.
pub async fn download_icon_detect_model(
    dest_path: &Path,
    cancel: &CancelToken,
) -> Result<PathBuf, IntelligenceError> {
    download_binary_asset(
        ICON_DETECT_MODEL_DOWNLOAD_URL,
        dest_path,
        ICON_DETECT_MIN_BYTES,
        "icon_detect",
        cancel,
    )
    .await
}

impl IconDetectSession {
    /// Loads `model_int8.onnx` strictly on the CPU execution provider.
    pub fn load(model_path: &Path, threads: usize) -> Result<Self, IntelligenceError> {
        if !is_valid_model_file(model_path, ICON_DETECT_MIN_BYTES) {
            return Err(IntelligenceError::ProviderUnavailable {
                detail: format!(
                    "missing or incomplete icon_detect model at `{}`",
                    model_path.display()
                ),
            });
        }
        let env = ort_cpu_environment()?;
        let session = load_cpu_session_file(&env, model_path, threads)?;
        Ok(Self { session })
    }

    /// Runs `640x640` letterboxed CPU inference on `frame` and returns screen-space boxes.
    pub fn detect(
        &mut self,
        frame: &CapturedFrame,
        origin: ScreenPoint,
    ) -> Result<Vec<IconCandidate>, IntelligenceError> {
        let (nchw, spec) = letterbox_bgra_to_640_nchw(frame)?;
        let input_view = ArrayViewD::from_shape(
            ndarray::IxDyn(&[1, 3, YOLO_INPUT_DIM, YOLO_INPUT_DIM]),
            &nchw,
        )
        .map_err(|err| IntelligenceError::ContextError {
            reason: format!("icon_detect tensor shape error: {err}"),
        })?;

        let run_inputs =
            inputs![TensorRef::from_array_view(input_view).map_err(ort_err("icon_detect input"))?];
        let outputs = self
            .session
            .run(run_inputs)
            .map_err(ort_err("icon_detect.run"))?;

        if outputs.len() == 0 {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: "icon_detect returned zero output tensors".to_string(),
            });
        }
        let extracted = outputs[0].try_extract_array::<f32>().map_err(|err| {
            IntelligenceError::InvalidModelResponse {
                reason: format!("failed extracting icon_detect output tensor: {err}"),
            }
        })?;
        let shape: Vec<usize> = extracted.shape().to_vec();
        let data = extracted
            .as_slice()
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "icon_detect output tensor not contiguous in memory".to_string(),
            })?;

        let dets = decode_yolov8_icon_detections(
            data,
            &shape,
            spec,
            origin,
            DEFAULT_CONF_THRESHOLD,
            DEFAULT_NMS_IOU_THRESHOLD,
        );
        tracing::debug!(?shape, detections = dets.len(), "icon_detect completed");
        Ok(dets)
    }
}

/// Resizes and pads a BGRA8 frame to `[1, 3, 640, 640]` RGB NCHW `f32` normalized in `[0, 1]`.
pub fn letterbox_bgra_to_640_nchw(
    frame: &CapturedFrame,
) -> Result<(Vec<f32>, LetterboxSpec), IntelligenceError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(IntelligenceError::ContextError {
            reason: "cannot letterbox empty frame".to_string(),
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

    let dim_f = YOLO_INPUT_DIM as f32;
    let scale = (dim_f / frame.width as f32).min(dim_f / frame.height as f32);
    let new_w = ((frame.width as f32) * scale).round().clamp(1.0, dim_f) as usize;
    let new_h = ((frame.height as f32) * scale).round().clamp(1.0, dim_f) as usize;
    let pad_x_px = (YOLO_INPUT_DIM - new_w) / 2;
    let pad_y_px = (YOLO_INPUT_DIM - new_h) / 2;

    let plane_len = YOLO_INPUT_DIM * YOLO_INPUT_DIM;
    let mut nchw = vec![114.0 / 255.0; 3 * plane_len];
    let inv_255 = 1.0 / 255.0;
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;

    for dy in 0..new_h {
        let sy = ((dy * src_h) / new_h).min(src_h - 1);
        let dst_row = (pad_y_px + dy) * YOLO_INPUT_DIM + pad_x_px;
        let src_row = sy * src_w;
        for dx in 0..new_w {
            let sx = ((dx * src_w) / new_w).min(src_w - 1);
            let s_idx = (src_row + sx) * 4;
            let d_idx = dst_row + dx;
            // BGRA -> RGB normalized [0, 1].
            nchw[d_idx] = f32::from(frame.bgra_pixels[s_idx + 2]) * inv_255;
            nchw[plane_len + d_idx] = f32::from(frame.bgra_pixels[s_idx + 1]) * inv_255;
            nchw[2 * plane_len + d_idx] = f32::from(frame.bgra_pixels[s_idx]) * inv_255;
        }
    }

    Ok((
        nchw,
        LetterboxSpec {
            src_width: frame.width,
            src_height: frame.height,
            scale,
            pad_x: pad_x_px as f32,
            pad_y: pad_y_px as f32,
        },
    ))
}

/// Decodes raw YOLOv8 output tensors (`[1, 5, N]` or `[1, N, 5]`) and runs NMS.
#[must_use]
pub fn decode_yolov8_icon_detections(
    tensor_data: &[f32],
    shape: &[usize],
    spec: LetterboxSpec,
    origin: ScreenPoint,
    conf_threshold: f32,
    iou_threshold: f32,
) -> Vec<IconCandidate> {
    if spec.scale <= 0.0 || shape.len() < 2 {
        return Vec::new();
    }

    let (dim_a, dim_b) = if shape.len() == 3 {
        (shape[1], shape[2])
    } else {
        (shape[0], shape[1])
    };
    let (channels, num_boxes, channels_first) = if dim_a >= 5 && (dim_b < 5 || dim_a <= dim_b) {
        (dim_a, dim_b, true)
    } else if dim_b >= 5 {
        (dim_b, dim_a, false)
    } else {
        return Vec::new();
    };

    if channels < 5 || num_boxes == 0 {
        return Vec::new();
    }
    let needed = channels.saturating_mul(num_boxes);
    if tensor_data.len() < needed {
        return Vec::new();
    }

    let read_val = |c: usize, b: usize| -> f32 {
        if channels_first {
            tensor_data[c * num_boxes + b]
        } else {
            tensor_data[b * channels + c]
        }
    };

    // Detect if model emitted normalized [0..1] box coords rather than 0..640 pixels.
    let mut max_coord = 0.0f32;
    let probe_step = (num_boxes / 64).max(1);
    for b in (0..num_boxes).step_by(probe_step) {
        for c in 0..4 {
            let v = read_val(c, b);
            if v.is_finite() {
                max_coord = max_coord.max(v.abs());
            }
        }
    }
    let coord_mult = if max_coord > 0.0 && max_coord <= 2.0 {
        YOLO_INPUT_DIM as f32
    } else {
        1.0
    };

    let mut raw_candidates = Vec::new();
    for b in 0..num_boxes {
        let mut best_conf = 0.0f32;
        for c in 4..channels {
            best_conf = best_conf.max(read_val(c, b));
        }
        if !best_conf.is_finite() || best_conf < conf_threshold {
            continue;
        }

        let cx = read_val(0, b) * coord_mult;
        let cy = read_val(1, b) * coord_mult;
        let w = read_val(2, b) * coord_mult;
        let h = read_val(3, b) * coord_mult;
        if w <= 0.0 || h <= 0.0 || !cx.is_finite() || !cy.is_finite() {
            continue;
        }

        let left_src = (((cx - 0.5 * w) - spec.pad_x) / spec.scale)
            .round()
            .clamp(0.0, spec.src_width as f32) as i32;
        let top_src = (((cy - 0.5 * h) - spec.pad_y) / spec.scale)
            .round()
            .clamp(0.0, spec.src_height as f32) as i32;
        let right_src = (((cx + 0.5 * w) - spec.pad_x) / spec.scale)
            .round()
            .clamp(0.0, spec.src_width as f32) as i32;
        let bottom_src = (((cy + 0.5 * h) - spec.pad_y) / spec.scale)
            .round()
            .clamp(0.0, spec.src_height as f32) as i32;

        let rect = Rect {
            left: origin.x.saturating_add(left_src),
            top: origin.y.saturating_add(top_src),
            right: origin.x.saturating_add(right_src),
            bottom: origin.y.saturating_add(bottom_src),
        };
        if rect.width() >= 6 && rect.height() >= 6 {
            raw_candidates.push(IconCandidate {
                rect,
                confidence: best_conf,
            });
        }
    }

    raw_candidates.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let iou_thresh = f64::from(iou_threshold);
    let mut kept: Vec<IconCandidate> = Vec::new();
    for cand in raw_candidates {
        if kept
            .iter()
            .any(|other| rect_iou(other.rect, cand.rect) > iou_thresh)
        {
            continue;
        }
        kept.push(cand);
    }
    kept
}

/// Conservative edge-contrast connected icon cluster fallback when `icon_detect` is not downloaded.
#[must_use]
pub fn detect_edge_contrast_icons(
    frame: &CapturedFrame,
    origin: ScreenPoint,
    max_icons: usize,
) -> Vec<IconCandidate> {
    detect_edge_contrast_icons_with_ocr(frame, origin, &[], max_icons)
}

/// OCR-masked pure-Rust connected-component icon detector (`2x2` gradient grid + vertical stroke merge)
/// preserving horizontal gaps between adjacent toolbar icons while suppressing text lines.
#[must_use]
pub fn detect_edge_contrast_icons_with_ocr(
    frame: &CapturedFrame,
    origin: ScreenPoint,
    ocr_regions: &[SomTextRegion],
    max_icons: usize,
) -> Vec<IconCandidate> {
    if max_icons == 0
        || frame.width < 12
        || frame.height < 12
        || frame.bgra_pixels.len() != CapturedFrame::expected_len(frame.width, frame.height)
    {
        return Vec::new();
    }

    const CELL: usize = 2;
    let w = frame.width as usize;
    let h = frame.height as usize;
    let gw = w / CELL;
    let gh = h / CELL;
    if gw < 4 || gh < 4 {
        return Vec::new();
    }

    const FLAG_OCR_MASKED: u8 = 1 << 0;
    const FLAG_EDGY: u8 = 1 << 1;
    const FLAG_ACTIVE: u8 = 1 << 2;
    const FLAG_VISITED: u8 = 1 << 3;

    let mut flags = vec![0u8; gw * gh];
    for region in ocr_regions {
        if !region.rect.is_valid() {
            continue;
        }
        let lx0 = region
            .rect
            .left
            .saturating_sub(origin.x)
            .saturating_sub(2)
            .max(0) as usize;
        let ly0 = region
            .rect
            .top
            .saturating_sub(origin.y)
            .saturating_sub(1)
            .max(0) as usize;
        let lx1 = region
            .rect
            .right
            .saturating_sub(origin.x)
            .saturating_add(2)
            .max(0) as usize;
        let ly1 = region
            .rect
            .bottom
            .saturating_sub(origin.y)
            .saturating_add(1)
            .max(0) as usize;
        let cx0 = (lx0 / CELL).min(gw);
        let cy0 = (ly0 / CELL).min(gh);
        let cx1 = lx1.div_ceil(CELL).min(gw);
        let cy1 = ly1.div_ceil(CELL).min(gh);
        for cy in cy0..cy1 {
            flags[cy * gw + cx0..cy * gw + cx1].fill(FLAG_OCR_MASKED);
        }
    }

    let mut cell_rgb = vec![[0i16; 3]; gw * gh];
    let cell_area = (CELL * CELL) as u32;
    let row_bytes = w * 4;
    for cy in 0..gh {
        let mask_row = &flags[cy * gw..(cy + 1) * gw];
        let y_base = cy * CELL;
        for (cx, &flag) in mask_row.iter().enumerate() {
            if (flag & FLAG_OCR_MASKED) != 0 {
                continue;
            }
            let (mut sum_b, mut sum_g, mut sum_r) = (0u32, 0u32, 0u32);
            let x_byte_off = cx * CELL * 4;
            for dy in 0..CELL {
                let start = (y_base + dy) * row_bytes + x_byte_off;
                for px in frame.bgra_pixels[start..start + CELL * 4].chunks_exact(4) {
                    sum_b += u32::from(px[0]);
                    sum_g += u32::from(px[1]);
                    sum_r += u32::from(px[2]);
                }
            }
            cell_rgb[cy * gw + cx] = [
                (sum_b / cell_area) as i16,
                (sum_g / cell_area) as i16,
                (sum_r / cell_area) as i16,
            ];
        }
    }

    let max_chan_diff = |a: [i16; 3], b: [i16; 3]| -> i16 {
        (a[0] - b[0])
            .abs()
            .max((a[1] - b[1]).abs())
            .max((a[2] - b[2]).abs())
    };
    for cy in 0..gh {
        for cx in 0..gw {
            let idx = cy * gw + cx;
            if (flags[idx] & FLAG_OCR_MASKED) != 0 {
                continue;
            }
            let center = cell_rgb[idx];
            let diff_right = if cx + 1 < gw && (flags[idx + 1] & FLAG_OCR_MASKED) == 0 {
                max_chan_diff(center, cell_rgb[idx + 1])
            } else {
                0
            };
            let diff_down = if cy + 1 < gh && (flags[(cy + 1) * gw + cx] & FLAG_OCR_MASKED) == 0 {
                max_chan_diff(center, cell_rgb[(cy + 1) * gw + cx])
            } else {
                0
            };
            if diff_right > 24 || diff_down > 24 {
                flags[idx] |= FLAG_EDGY | FLAG_ACTIVE;
            }
        }
    }

    // Bridge only 1-cell vertical gaps so stacked strokes (e.g. hamburger `≡`) stay united
    // without merging horizontally adjacent toolbar icons.
    for cy in 0..gh {
        for cx in 0..gw {
            let idx = cy * gw + cx;
            if (flags[idx] & FLAG_EDGY) == 0 {
                continue;
            }
            if cy + 1 < gh {
                let down = (cy + 1) * gw + cx;
                if (flags[down] & FLAG_OCR_MASKED) == 0 {
                    flags[down] |= FLAG_ACTIVE;
                }
            }
            if cy > 0 {
                let up = (cy - 1) * gw + cx;
                if (flags[up] & FLAG_OCR_MASKED) == 0 {
                    flags[up] |= FLAG_ACTIVE;
                }
            }
        }
    }

    let mut queue = VecDeque::new();
    let mut raw_boxes: Vec<(Rect, usize)> = Vec::new();

    for sy in 0..gh {
        for sx in 0..gw {
            let start = sy * gw + sx;
            if (flags[start] & FLAG_ACTIVE) == 0 || (flags[start] & FLAG_VISITED) != 0 {
                continue;
            }
            flags[start] |= FLAG_VISITED;
            queue.push_back((sx, sy));

            let mut min_x = sx;
            let mut max_x = sx;
            let mut min_y = sy;
            let mut max_y = sy;
            let mut cell_count = 0usize;

            while let Some((cx, cy)) = queue.pop_front() {
                cell_count += 1;
                min_x = min_x.min(cx);
                max_x = max_x.max(cx);
                min_y = min_y.min(cy);
                max_y = max_y.max(cy);

                for ny in cy.saturating_sub(1)..=(cy + 1).min(gh - 1) {
                    for nx in cx.saturating_sub(1)..=(cx + 1).min(gw - 1) {
                        let idx = ny * gw + nx;
                        if (flags[idx] & (FLAG_ACTIVE | FLAG_VISITED)) == FLAG_ACTIVE {
                            flags[idx] |= FLAG_VISITED;
                            queue.push_back((nx, ny));
                        }
                    }
                }
            }

            let px_w = ((max_x - min_x + 1) * CELL) as i32;
            let px_h = ((max_y - min_y + 1) * CELL) as i32;
            if px_w <= 84 && px_h <= 84 && cell_count >= 4 {
                raw_boxes.push((
                    Rect {
                        left: origin.x.saturating_add((min_x * CELL) as i32),
                        top: origin.y.saturating_add((min_y * CELL) as i32),
                        right: origin.x.saturating_add(((max_x + 1) * CELL) as i32),
                        bottom: origin.y.saturating_add(((max_y + 1) * CELL) as i32),
                    },
                    cell_count,
                ));
            }
        }
    }

    // Merge small vertically stacked strokes sharing >=50% horizontal overlap (e.g. `≡`, `!`, `i`).
    let mut merged: Vec<(Rect, usize)> = Vec::with_capacity(raw_boxes.len());
    for (rect, cells) in raw_boxes {
        let mut combined = false;
        for (existing, e_cells) in &mut merged {
            let ox = existing.right.min(rect.right) - existing.left.max(rect.left);
            let min_w = existing.width().min(rect.width());
            let v_gap = if rect.top >= existing.bottom {
                rect.top - existing.bottom
            } else if existing.top >= rect.bottom {
                existing.top - rect.bottom
            } else {
                0
            };
            if min_w > 0 && ox * 2 >= min_w && v_gap <= 8 {
                let next = Rect {
                    left: existing.left.min(rect.left),
                    top: existing.top.min(rect.top),
                    right: existing.right.max(rect.right),
                    bottom: existing.bottom.max(rect.bottom),
                };
                if next.width() <= 72 && next.height() <= 72 {
                    *existing = next;
                    *e_cells += cells;
                    combined = true;
                    break;
                }
            }
        }
        if !combined {
            merged.push((rect, cells));
        }
    }

    let mut out = Vec::new();
    for (rect, cell_count) in merged {
        let px_w = rect.width();
        let px_h = rect.height();
        let area_cells = ((px_w as usize) / CELL).max(1) * ((px_h as usize) / CELL).max(1);
        if (12..=84).contains(&px_w)
            && (12..=84).contains(&px_h)
            && cell_count >= 6
            && cell_count * 10 >= area_cells
            && px_w <= px_h * 3
            && px_h <= px_w * 3
        {
            out.push(IconCandidate {
                rect,
                confidence: 0.45,
            });
            if out.len() >= max_icons {
                break;
            }
        }
    }

    out
}

/// Computes a 64-bit gradient perceptual hash (`dHash`, 9x8 grayscale luminance) for an icon crop.
#[must_use]
pub fn compute_icon_dhash(frame: &CapturedFrame, origin: ScreenPoint, rect: Rect) -> Option<u64> {
    if frame.width == 0
        || frame.height == 0
        || frame.bgra_pixels.len() != CapturedFrame::expected_len(frame.width, frame.height)
    {
        return None;
    }
    let fw = frame.width as i32;
    let fh = frame.height as i32;
    let x0 = rect.left.saturating_sub(origin.x).clamp(0, fw);
    let y0 = rect.top.saturating_sub(origin.y).clamp(0, fh);
    let x1 = rect.right.saturating_sub(origin.x).clamp(0, fw);
    let y1 = rect.bottom.saturating_sub(origin.y).clamp(0, fh);
    let rw = x1 - x0;
    let rh = y1 - y0;
    if rw < 6 || rh < 6 {
        return None;
    }

    let mut luma = [[0i32; 9]; 8];
    for (gy, row) in luma.iter_mut().enumerate() {
        let py = y0 + ((gy as i32 * 2 + 1) * rh) / 16;
        let sy = py.clamp(y0, y1 - 1) as usize;
        for (gx, slot) in row.iter_mut().enumerate() {
            let px = x0 + ((gx as i32 * 2 + 1) * rw) / 18;
            let sx = px.clamp(x0, x1 - 1) as usize;
            let idx = (sy * frame.width as usize + sx) * 4;
            let b = i32::from(frame.bgra_pixels[idx]);
            let g = i32::from(frame.bgra_pixels[idx + 1]);
            let r = i32::from(frame.bgra_pixels[idx + 2]);
            *slot = (299 * r + 587 * g + 114 * b) / 1000;
        }
    }

    let mut hash = 0u64;
    let mut bit = 0u32;
    for row in &luma {
        for x in 0..8 {
            if row[x] > row[x + 1] {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    Some(hash)
}

/// Pure-Rust geometric shape heuristic identifying universal UI glyphs (`hamburger_menu`, `close_x`, `plus_add`).
#[must_use]
pub fn classify_icon_geometry(
    frame: &CapturedFrame,
    origin: ScreenPoint,
    rect: Rect,
) -> Option<&'static str> {
    if frame.width == 0
        || frame.height == 0
        || frame.bgra_pixels.len() != CapturedFrame::expected_len(frame.width, frame.height)
    {
        return None;
    }
    let fw = frame.width as i32;
    let fh = frame.height as i32;
    let x0 = rect.left.saturating_sub(origin.x).clamp(0, fw);
    let y0 = rect.top.saturating_sub(origin.y).clamp(0, fh);
    let x1 = rect.right.saturating_sub(origin.x).clamp(0, fw);
    let y1 = rect.bottom.saturating_sub(origin.y).clamp(0, fh);
    let rw = x1 - x0;
    let rh = y1 - y0;
    if rw < 10 || rh < 10 || rw > rh * 2 || rh > rw * 2 {
        return None;
    }

    let pixel_rgb = |lx: i32, ly: i32| -> [i16; 3] {
        let idx = ((ly as usize) * (frame.width as usize) + (lx as usize)) * 4;
        [
            i16::from(frame.bgra_pixels[idx]),
            i16::from(frame.bgra_pixels[idx + 1]),
            i16::from(frame.bgra_pixels[idx + 2]),
        ]
    };
    let bg = pixel_rgb(x0, y0);
    let is_fg = |c: [i16; 3]| -> bool {
        (c[0] - bg[0])
            .abs()
            .max((c[1] - bg[1]).abs())
            .max((c[2] - bg[2]).abs())
            > 32
    };

    let mut grid = [[false; 12]; 12];
    let mut total_fg = 0usize;
    for (gy, row) in grid.iter_mut().enumerate() {
        let py = (y0 + ((gy as i32 * 2 + 1) * rh) / 24).clamp(y0, y1 - 1);
        for (gx, cell) in row.iter_mut().enumerate() {
            let px = (x0 + ((gx as i32 * 2 + 1) * rw) / 24).clamp(x0, x1 - 1);
            let fg = is_fg(pixel_rgb(px, py));
            *cell = fg;
            if fg {
                total_fg += 1;
            }
        }
    }
    if !(12..=96).contains(&total_fg) {
        return None;
    }

    // 1. Hamburger menu: >= 3 separated horizontal bar rows with middle columns filled.
    let mut bar_rows = 0usize;
    let mut in_bar = false;
    for row in &grid {
        let mid_count = row[2..10].iter().filter(|&&b| b).count();
        if mid_count >= 6 {
            if !in_bar {
                bar_rows += 1;
                in_bar = true;
            }
        } else if mid_count <= 1 {
            in_bar = false;
        }
    }
    if bar_rows >= 3 {
        return Some("menu");
    }

    // 2. Plus (`+`) icon: middle row + middle col dense, all 4 corners empty.
    let corners_empty = !grid[1][1] && !grid[1][10] && !grid[10][1] && !grid[10][10];
    let mid_row_hits = grid[5][2..10]
        .iter()
        .chain(grid[6][2..10].iter())
        .filter(|&&b| b)
        .count();
    let mid_col_hits = (2..10).filter(|&r| grid[r][5] || grid[r][6]).count();
    if corners_empty && mid_row_hits >= 7 && mid_col_hits >= 7 {
        return Some("add");
    }

    // 3. Close (`X`) icon: both main diagonals active while edge midpoints are empty.
    let diag1 = (1..11).filter(|&i| grid[i][i]).count();
    let diag2 = (1..11).filter(|&i| grid[i][11 - i]).count();
    let edge_mids_empty = !grid[0][5] && !grid[5][0] && !grid[11][5] && !grid[5][11];
    if diag1 >= 7 && diag2 >= 7 && edge_mids_empty {
        return Some("close");
    }

    None
}

/// Segments a frame into hierarchical UI regions (`top_bar`, `left_sidebar`, `right_panel`,
/// `bottom_bar`, `modal`, `main_content`) using projection profiles, background color shifts,
/// 1px divider detection, and UIA container hints, then maps `marks` to containing sections.
#[must_use]
pub fn segment_ui_sections(
    frame: &CapturedFrame,
    origin: ScreenPoint,
    uia_elements: &[CompactElement],
    marks: &[CompactSomMark],
) -> Vec<UiSection> {
    if frame.width < 80
        || frame.height < 80
        || frame.bgra_pixels.len() != CapturedFrame::expected_len(frame.width, frame.height)
    {
        return Vec::new();
    }

    let w = frame.width as usize;
    let h = frame.height as usize;
    let x_step = (w / 120).max(2);
    let y_step = (h / 90).max(2);

    let luma_scaled_at = |x: usize, y: usize| -> i32 {
        let p = (y * w + x) * 4;
        299 * i32::from(frame.bgra_pixels[p + 2])
            + 587 * i32::from(frame.bgra_pixels[p + 1])
            + 114 * i32::from(frame.bgra_pixels[p])
    };
    let max_rgb_diff = |a: [i32; 3], b: [i32; 3]| -> i32 {
        (a[0] - b[0])
            .abs()
            .max((a[1] - b[1]).abs())
            .max((a[2] - b[2]).abs())
    };

    let mut row_means = vec![[0i32; 3]; h];
    let x_samples = (0..w).step_by(x_step).count().max(1) as i32;
    for (y, mean_slot) in row_means.iter_mut().enumerate() {
        let (mut sb, mut sg, mut sr) = (0i32, 0i32, 0i32);
        for x in (0..w).step_by(x_step) {
            let p = (y * w + x) * 4;
            sb += i32::from(frame.bgra_pixels[p]);
            sg += i32::from(frame.bgra_pixels[p + 1]);
            sr += i32::from(frame.bgra_pixels[p + 2]);
        }
        *mean_slot = [sb / x_samples, sg / x_samples, sr / x_samples];
    }

    // 1. Detect Top Bar split (`y` in 24..min(148, h/3)).
    let top_min = 24usize;
    let top_max = (h / 3).min(148);
    let mut best_top: Option<(i32, usize)> = None;
    for y in top_min..=top_max {
        if y + 2 >= h {
            break;
        }
        let shift = max_rgb_diff(row_means[y - 2], row_means[y + 2]);
        let mut edge_hits = 0i32;
        for x in (0..w).step_by(x_step) {
            if (luma_scaled_at(x, y) - luma_scaled_at(x, y - 1)).abs() > 16_000 {
                edge_hits += 1;
            }
        }
        let edge_pct = (edge_hits * 100) / x_samples;
        if shift >= 10 || edge_pct >= 55 {
            let score = shift + edge_pct * 2;
            if best_top.is_none_or(|(bs, _)| score > bs) {
                best_top = Some((score, y));
            }
        }
    }
    let content_top = best_top.map_or(0usize, |(_, y)| y);

    // 2. Detect Bottom Bar split (`y` in max(content_top+48, h-96)..h-22).
    let bot_min = (content_top + 48).max(h.saturating_sub(96));
    let bot_max = h.saturating_sub(22);
    let mut best_bot: Option<(i32, usize)> = None;
    if bot_min < bot_max {
        for y in bot_min..=bot_max {
            if y + 2 >= h {
                break;
            }
            let shift = max_rgb_diff(row_means[y - 2], row_means[y + 2]);
            let mut edge_hits = 0i32;
            for x in (0..w).step_by(x_step) {
                if (luma_scaled_at(x, y) - luma_scaled_at(x, y - 1)).abs() > 16_000 {
                    edge_hits += 1;
                }
            }
            let edge_pct = (edge_hits * 100) / x_samples;
            if shift >= 10 || edge_pct >= 60 {
                let score = shift + edge_pct * 2;
                if best_bot.is_none_or(|(bs, _)| score > bs) {
                    best_bot = Some((score, y));
                }
            }
        }
    }
    let content_bottom = best_bot.map_or(h, |(_, y)| y);

    // 3. Detect Left Sidebar & Right Panel inside `content_top..content_bottom` using
    // row-major streaming to stay inside L1/L2 cache instead of striding across full columns.
    let band_samples = (content_top..content_bottom).step_by(y_step).count().max(1) as i32;
    let left_min = 40usize;
    let left_max = ((w * 42) / 100).min(w.saturating_sub(3));
    let right_min = ((w * 58) / 100).max(left_min + 1);
    let right_max = w.saturating_sub(40).min(w.saturating_sub(3));

    let mut col_sums = vec![[0u32; 3]; w];
    let mut col_edges = vec![0i32; w];
    for y in (content_top..content_bottom).step_by(y_step) {
        let row = &frame.bgra_pixels[y * w * 4..(y + 1) * w * 4];
        for (px, sum_slot) in row.chunks_exact(4).zip(col_sums.iter_mut()) {
            sum_slot[0] += u32::from(px[0]);
            sum_slot[1] += u32::from(px[1]);
            sum_slot[2] += u32::from(px[2]);
        }
        if left_min <= left_max {
            for (idx, slot) in col_edges[left_min..=left_max].iter_mut().enumerate() {
                let x = left_min + idx;
                if (luma_scaled_at(x, y) - luma_scaled_at(x - 1, y)).abs() > 16_000 {
                    *slot += 1;
                }
            }
        }
        if right_min <= right_max {
            let start = right_min.max(left_max.saturating_add(1));
            for (idx, slot) in col_edges[start..=right_max].iter_mut().enumerate() {
                let x = start + idx;
                if (luma_scaled_at(x, y) - luma_scaled_at(x - 1, y)).abs() > 16_000 {
                    *slot += 1;
                }
            }
        }
    }

    let col_means: Vec<[i32; 3]> = col_sums
        .iter()
        .map(|s| {
            [
                s[0] as i32 / band_samples,
                s[1] as i32 / band_samples,
                s[2] as i32 / band_samples,
            ]
        })
        .collect();

    let mut best_left: Option<(i32, usize)> = None;
    if left_min < left_max {
        for x in left_min..=left_max {
            let shift = max_rgb_diff(col_means[x - 2], col_means[x + 2]);
            let edge_pct = (col_edges[x] * 100) / band_samples;
            if shift >= 10 || edge_pct >= 60 {
                let score = shift + edge_pct * 2;
                if best_left.is_none_or(|(bs, _)| score > bs) {
                    best_left = Some((score, x));
                }
            }
        }
    }
    let content_left = best_left.map_or(0usize, |(_, x)| x);

    let r_min = ((w * 58) / 100).max(content_left + 80);
    let mut best_right: Option<(i32, usize)> = None;
    if r_min < right_max {
        for x in r_min..=right_max {
            let shift = max_rgb_diff(col_means[x - 2], col_means[x + 2]);
            let edge_pct = (col_edges[x] * 100) / band_samples;
            if shift >= 10 || edge_pct >= 60 {
                let score = shift + edge_pct * 2;
                if best_right.is_none_or(|(bs, _)| score > bs) {
                    best_right = Some((score, x));
                }
            }
        }
    }
    let content_right = best_right.map_or(w, |(_, x)| x);

    let to_screen_rect = |l: usize, t: usize, r: usize, b: usize| -> Rect {
        Rect {
            left: origin.x.saturating_add(l as i32),
            top: origin.y.saturating_add(t as i32),
            right: origin.x.saturating_add(r as i32),
            bottom: origin.y.saturating_add(b as i32),
        }
    };

    let mut sections: Vec<UiSection> = Vec::new();
    if content_top > 0 {
        sections.push(UiSection {
            id: 0,
            kind: "top_bar".to_string(),
            label: "Top Bar / Header".to_string(),
            rect: to_screen_rect(0, 0, w, content_top),
            mark_ids: Vec::new(),
        });
    }
    if content_left > 0 && content_bottom > content_top {
        sections.push(UiSection {
            id: 0,
            kind: "left_sidebar".to_string(),
            label: "Left Sidebar".to_string(),
            rect: to_screen_rect(0, content_top, content_left, content_bottom),
            mark_ids: Vec::new(),
        });
    }
    if content_right > content_left && content_bottom > content_top {
        sections.push(UiSection {
            id: 0,
            kind: "main_content".to_string(),
            label: "Main Content".to_string(),
            rect: to_screen_rect(content_left, content_top, content_right, content_bottom),
            mark_ids: Vec::new(),
        });
    }
    if content_right < w && content_bottom > content_top {
        sections.push(UiSection {
            id: 0,
            kind: "right_panel".to_string(),
            label: "Right Panel".to_string(),
            rect: to_screen_rect(content_right, content_top, w, content_bottom),
            mark_ids: Vec::new(),
        });
    }
    if content_bottom < h {
        sections.push(UiSection {
            id: 0,
            kind: "bottom_bar".to_string(),
            label: "Bottom Bar".to_string(),
            rect: to_screen_rect(0, content_bottom, w, h),
            mark_ids: Vec::new(),
        });
    }

    // 4. Incorporate UIA dialog/modal/toolbar containers if distinct from existing visual splits.
    let frame_area = i64::from(frame.width) * i64::from(frame.height);
    for el in uia_elements {
        if !el.is_enabled || !el.rect.is_valid() {
            continue;
        }
        let ct = el.control_type_name.to_ascii_lowercase();
        let name_l = el.name.to_ascii_lowercase();
        let el_area = i64::from(el.rect.width()) * i64::from(el.rect.height());
        let is_modal = (ct == "window" || name_l.contains("dialog") || name_l.contains("modal"))
            && el.rect.width() >= 120
            && el.rect.height() >= 80
            && el_area * 10 < frame_area * 8;
        let is_toolbar = matches!(ct.as_str(), "toolbar" | "menubar" | "tab")
            && el.rect.width() >= 100
            && el.rect.height() >= 20
            && !sections.iter().any(|s| rect_iou(s.rect, el.rect) > 0.65);
        if is_modal || is_toolbar {
            let kind = if is_modal { "modal" } else { "toolbar" };
            let label = if el.name.trim().is_empty() {
                if is_modal {
                    "Modal / Dialog".to_string()
                } else {
                    "Toolbar".to_string()
                }
            } else {
                cap_som_label(&redact_secrets(el.name.trim()), 48)
            };
            sections.push(UiSection {
                id: 0,
                kind: kind.to_string(),
                label,
                rect: el.rect,
                mark_ids: Vec::new(),
            });
        }
    }

    sections.sort_by(|a, b| {
        a.rect
            .top
            .cmp(&b.rect.top)
            .then_with(|| a.rect.left.cmp(&b.rect.left))
    });
    for (idx, sec) in sections.iter_mut().enumerate() {
        sec.id = idx + 1;
    }

    // Assign each SoM mark to its tightest containing section (modals win over main_content).
    for mark in marks {
        let best_sec_idx = sections
            .iter()
            .enumerate()
            .filter(|(_, s)| s.rect.contains(mark.center.x, mark.center.y))
            .min_by_key(|(_, s)| i64::from(s.rect.width()) * i64::from(s.rect.height()))
            .map(|(idx, _)| idx);
        if let Some(idx) = best_sec_idx {
            sections[idx].mark_ids.push(mark.id);
        }
    }

    sections
}

fn cap_som_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
}

/// Fuses UIA elements, OCR lines, and icon boxes, deduplicating `IoU > 0.55` in priority order.
#[must_use]
pub fn fuse_som_marks(
    uia_elements: &[CompactElement],
    ocr_regions: &[SomTextRegion],
    icon_candidates: &[IconCandidate],
    max_marks: usize,
) -> Vec<CompactSomMark> {
    if max_marks == 0 {
        return Vec::new();
    }

    let mut accepted: Vec<CompactSomMark> = Vec::new();

    // 1. UIA controls (highest semantic priority, skipping huge window/panel wrappers).
    for el in uia_elements {
        if !el.is_enabled || !el.rect.is_valid() {
            continue;
        }
        let area = i64::from(el.rect.width()) * i64::from(el.rect.height());
        let is_container = matches!(
            el.control_type_name.to_ascii_lowercase().as_str(),
            "window" | "pane" | "region" | "group" | "document"
        );
        if area >= MAX_UIA_CONTAINER_AREA_PX && is_container {
            continue;
        }
        let label_raw = if !el.name.trim().is_empty() {
            el.name.trim().to_string()
        } else if !el.control_type_name.trim().is_empty() {
            el.control_type_name.trim().to_string()
        } else {
            continue;
        };
        if let Some(center) = el.rect.center() {
            accepted.push(CompactSomMark {
                id: 0,
                source: "uia".to_string(),
                label: cap_som_label(&redact_secrets(&label_raw), 120),
                rect: el.rect,
                center,
            });
        }
    }

    // 2. Built-in Windows OCR text elements (deduped against higher-priority marks).
    for region in ocr_regions {
        let trimmed = region.text.trim();
        if trimmed.is_empty() || !region.rect.is_valid() {
            continue;
        }
        if accepted
            .iter()
            .any(|m| rect_iou(m.rect, region.rect) > FUSION_DEDUP_IOU_THRESHOLD)
        {
            continue;
        }
        if let Some(center) = region.rect.center() {
            accepted.push(CompactSomMark {
                id: 0,
                source: "ocr".to_string(),
                label: cap_som_label(&redact_secrets(trimmed), 120),
                rect: region.rect,
                center,
            });
        }
    }

    // 3. Icon detections (unlabeled controls/icons).
    let mut icon_idx = 0usize;
    for icon in icon_candidates {
        if !icon.rect.is_valid() {
            continue;
        }
        if accepted
            .iter()
            .any(|m| rect_iou(m.rect, icon.rect) > FUSION_DEDUP_IOU_THRESHOLD)
        {
            continue;
        }
        if let Some(center) = icon.rect.center() {
            icon_idx += 1;
            accepted.push(CompactSomMark {
                id: 0,
                source: "icon".to_string(),
                label: format!("icon #{icon_idx}"),
                rect: icon.rect,
                center,
            });
        }
    }

    // Truncate in priority order (UIA -> OCR -> heuristic icons) before spatial badge numbering.
    accepted.truncate(max_marks);
    accepted.sort_by(|a, b| {
        a.rect
            .top
            .cmp(&b.rect.top)
            .then_with(|| a.rect.left.cmp(&b.rect.left))
    });
    for (idx, mark) in accepted.iter_mut().enumerate() {
        mark.id = idx + 1;
    }

    accepted
}

fn rect_iou(a: Rect, b: Rect) -> f64 {
    let ix_left = a.left.max(b.left);
    let iy_top = a.top.max(b.top);
    let ix_right = a.right.min(b.right);
    let iy_bottom = a.bottom.min(b.bottom);
    if ix_right <= ix_left || iy_bottom <= iy_top {
        return 0.0;
    }
    let inter = f64::from(ix_right - ix_left) * f64::from(iy_bottom - iy_top);
    let area_a = f64::from(a.width()) * f64::from(a.height());
    let area_b = f64::from(b.width()) * f64::from(b.height());
    let union = area_a + area_b - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// Clones `frame` and paints high-contrast numbered Set-of-Marks boxes & pill badges.
#[must_use]
pub fn paint_som_marks(
    frame: &CapturedFrame,
    origin: ScreenPoint,
    marks: &[CompactSomMark],
) -> CapturedFrame {
    let mut out = frame.clone();
    paint_som_marks_in_place(&mut out, origin, marks);
    out
}

/// Paints high-contrast numbered Set-of-Marks boxes & pill badges onto `frame` in place,
/// avoiding a multi-megabyte full-frame clone when the caller owns the buffer.
pub fn paint_som_marks_in_place(
    out: &mut CapturedFrame,
    origin: ScreenPoint,
    marks: &[CompactSomMark],
) {
    paint_som_marks_scaled_in_place(out, origin, marks, 1.0, 1.0);
}

/// Paints SoM boxes & pill badges onto a possibly downscaled `out` frame using `scale_x`/`scale_y`
/// (`physical_offset = scaled_offset * scale`), keeping `marks` coordinates 1:1 physical desktop pixels.
pub fn paint_som_marks_scaled_in_place(
    out: &mut CapturedFrame,
    origin: ScreenPoint,
    marks: &[CompactSomMark],
    scale_x: f64,
    scale_y: f64,
) {
    if out.width == 0
        || out.height == 0
        || out.bgra_pixels.len() != CapturedFrame::expected_len(out.width, out.height)
    {
        return;
    }

    let fw = out.width as i32;
    let fh = out.height as i32;
    let inv_x = if scale_x > 0.0 { 1.0 / scale_x } else { 1.0 };
    let inv_y = if scale_y > 0.0 { 1.0 / scale_y } else { 1.0 };
    #[allow(clippy::cast_possible_truncation)]
    let map_x = |px: i32| ((f64::from(px.saturating_sub(origin.x))) * inv_x).round() as i32;
    #[allow(clippy::cast_possible_truncation)]
    let map_y = |py: i32| ((f64::from(py.saturating_sub(origin.y))) * inv_y).round() as i32;

    let mut placed_badges: Vec<Rect> = Vec::with_capacity(marks.len());
    let skip_dense_uia = marks.len() > 20;

    for mark in marks {
        if skip_dense_uia && mark.source == "uia" {
            continue;
        }
        let left = map_x(mark.rect.left);
        let top = map_y(mark.rect.top);
        let local = Rect {
            left,
            top,
            right: map_x(mark.rect.right).max(left + 1),
            bottom: map_y(mark.rect.bottom).max(top + 1),
        };
        if local.right <= 0 || local.bottom <= 0 || local.left >= fw || local.top >= fh {
            continue;
        }

        // BGRA palette: Cyan-blue for UIA, Amber for OCR, Magenta-orange for icons.
        // 75% alpha badge fill (`0xBF`) avoids fully occluding small toolbar glyphs underneath.
        let (border_bgra, badge_bg) = match mark.source.as_str() {
            "ocr" => ([0x00, 0xA8, 0xFF, 0xFF], [0x00, 0x7A, 0xCC, 0xBF]),
            "icon" => ([0xAA, 0x55, 0xFF, 0xFF], [0x7E, 0x22, 0xCE, 0xBF]),
            _ => ([0xF8, 0xBD, 0x38, 0xFF], [0xC7, 0x84, 0x02, 0xBF]),
        };

        draw_rect_border(&mut out.bgra_pixels, fw, fh, local, 1, border_bgra);

        let scale = if fw >= 960 { 2 } else { 1 };
        let id_str = mark.id.to_string();
        let digit_count = id_str.len() as i32;
        let pad = 2 * scale;
        let char_adv = 6 * scale;
        let badge_w = digit_count * char_adv + pad * 2 - scale;
        let badge_h = 7 * scale + pad * 2;
        let is_small_icon = local.width() <= 36 || local.height() <= 36;
        let gap = 2;

        // Place badges outside small icons with collision avoidance against already-placed pills.
        let candidates = if is_small_icon {
            [
                (local.left, local.top - badge_h - gap),
                (local.right + gap, local.top),
                (local.left, local.bottom + gap),
                (local.left - badge_w - gap, local.top),
                (local.right - badge_w, local.top - badge_h - gap),
            ]
        } else {
            [
                (local.left, local.top - badge_h),
                (local.left, local.top),
                (local.right - badge_w, local.top - badge_h),
                (local.left, local.bottom + gap),
                (local.right + gap, local.top),
            ]
        };

        let mut chosen = Rect {
            left: candidates[0].0.clamp(0, (fw - badge_w).max(0)),
            top: candidates[0].1.clamp(0, (fh - badge_h).max(0)),
            right: candidates[0].0.clamp(0, (fw - badge_w).max(0)) + badge_w,
            bottom: candidates[0].1.clamp(0, (fh - badge_h).max(0)) + badge_h,
        };
        for (cx, cy) in candidates {
            let bx = cx.clamp(0, (fw - badge_w).max(0));
            let by = cy.clamp(0, (fh - badge_h).max(0));
            let cand = Rect {
                left: bx,
                top: by,
                right: bx + badge_w,
                bottom: by + badge_h,
            };
            let collides = placed_badges.iter().any(|p| {
                cand.left < p.right
                    && cand.right > p.left
                    && cand.top < p.bottom
                    && cand.bottom > p.top
            });
            if !collides {
                chosen = cand;
                break;
            }
        }
        placed_badges.push(chosen);
        let bx = chosen.left;
        let by = chosen.top;

        // Draw a 1px leader tick when placed outside a small icon.
        if is_small_icon
            && (by >= local.bottom
                || chosen.bottom <= local.top
                || bx >= local.right
                || chosen.right <= local.left)
        {
            let lx = ((local.left + local.right) / 2).clamp(0, fw - 1);
            let ly = ((local.top + local.bottom) / 2).clamp(0, fh - 1);
            let tx = ((bx + chosen.right) / 2).clamp(0, fw - 1);
            let ty = ((by + chosen.bottom) / 2).clamp(0, fh - 1);
            let steps = (tx - lx).abs().max((ty - ly).abs()).clamp(1, 12);
            for s in 0..=steps {
                let px = lx + (tx - lx) * s / steps;
                let py = ly + (ty - ly) * s / steps;
                let idx = ((py as usize) * (fw as usize) + (px as usize)) * 4;
                if idx + 4 <= out.bgra_pixels.len() {
                    out.bgra_pixels[idx..idx + 4].copy_from_slice(&border_bgra);
                }
            }
        }

        fill_rect_alpha(&mut out.bgra_pixels, fw, fh, chosen, badge_bg);

        for (i, ch) in id_str.bytes().enumerate() {
            let glyph = digit_glyph(ch);
            let gx = bx + pad + (i as i32) * char_adv;
            let gy = by + pad;
            draw_glyph_scaled(
                &mut out.bgra_pixels,
                (fw, fh),
                (gx, gy),
                glyph,
                scale,
                [0xFF, 0xFF, 0xFF, 0xFF],
            );
        }
    }
}

fn fill_rect_alpha(buf: &mut [u8], fw: i32, fh: i32, rect: Rect, bgra: [u8; 4]) {
    let x0 = rect.left.clamp(0, fw) as usize;
    let x1 = rect.right.clamp(0, fw) as usize;
    let y0 = rect.top.clamp(0, fh) as usize;
    let y1 = rect.bottom.clamp(0, fh) as usize;
    let a = u16::from(bgra[3]);
    let inv = 255u16 - a;
    let stride = (fw as usize) * 4;
    for y in y0..y1 {
        let row = y * stride;
        for x in x0..x1 {
            let i = row + x * 4;
            if i + 3 < buf.len() {
                buf[i] = ((u16::from(bgra[0]) * a + u16::from(buf[i]) * inv + 127) / 255) as u8;
                buf[i + 1] =
                    ((u16::from(bgra[1]) * a + u16::from(buf[i + 1]) * inv + 127) / 255) as u8;
                buf[i + 2] =
                    ((u16::from(bgra[2]) * a + u16::from(buf[i + 2]) * inv + 127) / 255) as u8;
                buf[i + 3] = 0xFF;
            }
        }
    }
}

/// Overlays subtle screen-space pixel coordinate ruler ticks, live mouse cursor crosshair,
/// and optional target canvas border onto a screenshot copy before sending to a VLM.
pub fn paint_vision_telemetry_grid_in_place(
    out: &mut CapturedFrame,
    origin: ScreenPoint,
    cursor_pos: Option<ScreenPoint>,
    canvas_roi: Option<Rect>,
) {
    paint_vision_telemetry_grid_scaled_in_place(out, origin, cursor_pos, canvas_roi, 1.0, 1.0);
}

/// Scaled version of [`paint_vision_telemetry_grid_in_place`] keeping numeric ruler ticks in
/// physical desktop pixels when `out` has been downscaled by `(scale_x, scale_y)`.
pub fn paint_vision_telemetry_grid_scaled_in_place(
    out: &mut CapturedFrame,
    origin: ScreenPoint,
    cursor_pos: Option<ScreenPoint>,
    canvas_roi: Option<Rect>,
    scale_x: f64,
    scale_y: f64,
) {
    if out.width < 120
        || out.height < 120
        || out.bgra_pixels.len() != CapturedFrame::expected_len(out.width, out.height)
    {
        return;
    }

    let fw = out.width as i32;
    let fh = out.height as i32;
    let sx = if scale_x > 0.0 { scale_x } else { 1.0 };
    let sy = if scale_y > 0.0 { scale_y } else { 1.0 };
    let inv_x = 1.0 / sx;
    let inv_y = 1.0 / sy;
    #[allow(clippy::cast_possible_truncation)]
    let phys_w = (f64::from(fw) * sx).round() as i32;
    #[allow(clippy::cast_possible_truncation)]
    let phys_h = (f64::from(fh) * sy).round() as i32;
    #[allow(clippy::cast_possible_truncation)]
    let map_x = |gx: i32| ((f64::from(gx - origin.x)) * inv_x).round() as i32;
    #[allow(clippy::cast_possible_truncation)]
    let map_y = |gy: i32| ((f64::from(gy - origin.y)) * inv_y).round() as i32;
    let step = 200i32;

    // 1. Subtle 200px coordinate crosshair markers across frame interior (non-destructive alpha blend).
    let first_gx = ((origin.x + step - 1).div_euclid(step)) * step;
    let first_gy = ((origin.y + step - 1).div_euclid(step)) * step;
    let mut gy = first_gy;
    while gy < origin.y + phys_h {
        let ly = map_y(gy);
        let mut gx = first_gx;
        while gx < origin.x + phys_w {
            let lx = map_x(gx);
            for d in -4..=4 {
                blend_pixel(
                    &mut out.bgra_pixels,
                    fw,
                    fh,
                    lx + d,
                    ly,
                    [0xEE, 0xA8, 0x20],
                    96,
                );
                if d != 0 {
                    blend_pixel(
                        &mut out.bgra_pixels,
                        fw,
                        fh,
                        lx,
                        ly + d,
                        [0xEE, 0xA8, 0x20],
                        96,
                    );
                }
            }
            gx += step;
        }
        gy += step;
    }

    // 2. Top and left edge crisp scaled numeric coordinate ticks every 200 physical pixels
    // (slate-teal pill background distinguishes axis coordinates from cyan/amber/purple SoM IDs).
    let ruler_scale = if fw >= 960 { 2 } else { 1 };
    let ruler_bg = [0x4A, 0x4E, 0x16, 0xFF];
    let mut gx = first_gx;
    while gx < origin.x + phys_w {
        let lx = map_x(gx);
        if lx >= 64 && lx < fw - 72 {
            draw_small_number_tag(
                &mut out.bgra_pixels,
                (fw, fh),
                (lx + 2, 2),
                gx,
                ruler_scale,
                ruler_bg,
            );
        }
        gx += step;
    }
    let mut gy = first_gy;
    while gy < origin.y + phys_h {
        let ly = map_y(gy);
        if ly >= 28 && ly < fh - 28 {
            draw_small_number_tag(
                &mut out.bgra_pixels,
                (fw, fh),
                (2, ly + 2),
                gy,
                ruler_scale,
                ruler_bg,
            );
        }
        gy += step;
    }

    // 3. Optional canvas ROI frame highlight (emerald corner ticks).
    if let Some(roi) = canvas_roi {
        let local = Rect {
            left: map_x(roi.left),
            top: map_y(roi.top),
            right: map_x(roi.right).max(map_x(roi.left) + 1),
            bottom: map_y(roi.bottom).max(map_y(roi.top) + 1),
        };
        if local.is_valid() {
            draw_rect_border(
                &mut out.bgra_pixels,
                fw,
                fh,
                local,
                2,
                [0x60, 0xD0, 0x20, 0xFF],
            );
        }
    }

    // 4. Live cursor marker (+ crosshair) so the VLM visually verifies cursor placement.
    if let Some(pt) = cursor_pos {
        let cx = map_x(pt.x);
        let cy = map_y(pt.y);
        if cx >= 0 && cy >= 0 && cx < fw && cy < fh {
            for d in -10..=10 {
                put_pixel(
                    &mut out.bgra_pixels,
                    fw,
                    fh,
                    cx + d,
                    cy,
                    [0x20, 0x20, 0xFF, 0xFF],
                );
                put_pixel(
                    &mut out.bgra_pixels,
                    fw,
                    fh,
                    cx,
                    cy + d,
                    [0x20, 0x20, 0xFF, 0xFF],
                );
            }
            for d in -6..=6 {
                put_pixel(
                    &mut out.bgra_pixels,
                    fw,
                    fh,
                    cx + d,
                    cy + 1,
                    [0xFF, 0xFF, 0xFF, 0xFF],
                );
                put_pixel(
                    &mut out.bgra_pixels,
                    fw,
                    fh,
                    cx + 1,
                    cy + d,
                    [0xFF, 0xFF, 0xFF, 0xFF],
                );
            }
        }
    }
}

fn blend_pixel(buf: &mut [u8], fw: i32, fh: i32, x: i32, y: i32, bgr: [u8; 3], alpha: u16) {
    if x < 0 || y < 0 || x >= fw || y >= fh {
        return;
    }
    let idx = ((y * fw + x) * 4) as usize;
    if idx + 3 >= buf.len() {
        return;
    }
    let inv = 255 - alpha;
    buf[idx] = ((u16::from(buf[idx]) * inv + u16::from(bgr[0]) * alpha) / 255) as u8;
    buf[idx + 1] = ((u16::from(buf[idx + 1]) * inv + u16::from(bgr[1]) * alpha) / 255) as u8;
    buf[idx + 2] = ((u16::from(buf[idx + 2]) * inv + u16::from(bgr[2]) * alpha) / 255) as u8;
}

fn draw_small_number_tag(
    buf: &mut [u8],
    (fw, fh): (i32, i32),
    (bx, by): (i32, i32),
    value: i32,
    scale: i32,
    bg_bgra: [u8; 4],
) {
    let s = scale.max(1);
    let text = value.to_string();
    let pad = 2 * s;
    let adv = 6 * s;
    let w = (text.len() as i32) * adv + pad * 2 - s;
    let h = 7 * s + pad * 2;
    let rx = bx.clamp(0, (fw - w).max(0));
    let ry = by.clamp(0, (fh - h).max(0));
    fill_rect(
        buf,
        fw,
        fh,
        Rect {
            left: rx,
            top: ry,
            right: rx + w,
            bottom: ry + h,
        },
        bg_bgra,
    );
    for (i, ch) in text.bytes().enumerate() {
        if ch == b'-' {
            fill_rect(
                buf,
                fw,
                fh,
                Rect {
                    left: rx + pad + (i as i32) * adv,
                    top: ry + pad + 3 * s,
                    right: rx + pad + (i as i32) * adv + 4 * s,
                    bottom: ry + pad + 4 * s,
                },
                [0xFF, 0xFF, 0xFF, 0xFF],
            );
        } else {
            draw_glyph_scaled(
                buf,
                (fw, fh),
                (rx + pad + (i as i32) * adv, ry + pad),
                digit_glyph(ch),
                s,
                [0xFF, 0xFF, 0xFF, 0xFF],
            );
        }
    }
}

/// Fuses pre-detected icons with UIA elements and OCR regions, segments UI layout sections,
/// enriches unlabeled icons via perceptual `dHash`/geometry/adjacent-text pairing, and paints marks.
pub fn apply_som_grounding_with_icons(
    ctx: &mut CompactContext,
    origin: ScreenPoint,
    ocr_regions: &[SomTextRegion],
    icons: &[IconCandidate],
) -> usize {
    apply_som_grounding_with_memory(ctx, origin, ocr_regions, icons, &[])
}

/// Populates `ctx.som_marks` and `ctx.sections` from `ctx.screenshot` without painting badges yet.
/// Same as [`compute_som_grounding_with_memory`], reading an explicit immutable `frame`
/// without moving a screenshot into `ctx.screenshot`.
pub fn compute_som_grounding_on_frame(
    ctx: &mut CompactContext,
    frame: &CapturedFrame,
    origin: ScreenPoint,
    ocr_regions: &[SomTextRegion],
    icons: &[IconCandidate],
    cached_icon_labels: &[(u64, String)],
) -> usize {
    let mut marks = fuse_som_marks(&ctx.elements, ocr_regions, icons, DEFAULT_MAX_SOM_MARKS);
    enrich_icon_mark_labels(frame, origin, &mut marks, ocr_regions, cached_icon_labels);
    let sections = segment_ui_sections(frame, origin, &ctx.elements, &marks);
    ctx.sections = sections;
    ctx.som_marks = marks;
    ctx.som_marks.len()
}

/// Fuses UIA + OCR + icons into `ctx.som_marks` and `ctx.sections` without mutating pixels yet,
/// checking cached `(dhash, label)` pairs so recurring custom icon badges carry known labels.
pub fn compute_som_grounding_with_memory(
    ctx: &mut CompactContext,
    origin: ScreenPoint,
    ocr_regions: &[SomTextRegion],
    icons: &[IconCandidate],
    cached_icon_labels: &[(u64, String)],
) -> usize {
    let Some(frame) = ctx.screenshot.take() else {
        return 0;
    };
    let count =
        compute_som_grounding_on_frame(ctx, &frame, origin, ocr_regions, icons, cached_icon_labels);
    ctx.screenshot = Some(frame);
    count
}

/// Same as [`apply_som_grounding_with_icons`], additionally consulting cached `(icon_dhash, label)`
/// pairs from SQLite memory before painting SoM tags onto `ctx.screenshot`.
pub fn apply_som_grounding_with_memory(
    ctx: &mut CompactContext,
    origin: ScreenPoint,
    ocr_regions: &[SomTextRegion],
    icons: &[IconCandidate],
    cached_icon_labels: &[(u64, String)],
) -> usize {
    let count =
        compute_som_grounding_with_memory(ctx, origin, ocr_regions, icons, cached_icon_labels);
    if let Some(frame) = ctx.screenshot.as_mut()
        && !ctx.som_marks.is_empty()
    {
        paint_som_marks_in_place(frame, origin, &ctx.som_marks);
    }
    count
}

fn enrich_icon_mark_labels(
    frame: &CapturedFrame,
    origin: ScreenPoint,
    marks: &mut [CompactSomMark],
    ocr_regions: &[SomTextRegion],
    cached_icon_labels: &[(u64, String)],
) {
    for mark in marks {
        if mark.source != "icon" {
            continue;
        }
        // 1. Lookup cached app-specific icon dHash (Hamming distance <= 4).
        if !cached_icon_labels.is_empty()
            && let Some(hash) = compute_icon_dhash(frame, origin, mark.rect)
        {
            if let Some((_, cached_lbl)) = cached_icon_labels
                .iter()
                .filter(|(h, _)| (h ^ hash).count_ones() <= 4)
                .min_by_key(|(h, _)| (h ^ hash).count_ones())
            {
                mark.label = cap_som_label(
                    &redact_secrets(&format!("{} ({cached_lbl})", mark.label)),
                    120,
                );
                continue;
            }
        }
        // 2. Pair with adjacent horizontal OCR label on the same toolbar/row.
        let mut best_ocr: Option<(i32, &str)> = None;
        for ocr in ocr_regions {
            let trimmed = ocr.text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let oy = mark.rect.bottom.min(ocr.rect.bottom) - mark.rect.top.max(ocr.rect.top);
            let min_h = mark.rect.height().min(ocr.rect.height());
            if min_h <= 0 || oy * 2 < min_h {
                continue;
            }
            let h_gap = if ocr.rect.left >= mark.rect.right {
                ocr.rect.left - mark.rect.right
            } else if mark.rect.left >= ocr.rect.right {
                mark.rect.left - ocr.rect.right
            } else {
                0
            };
            if (0..=18).contains(&h_gap) && best_ocr.is_none_or(|(bg, _)| h_gap < bg) {
                best_ocr = Some((h_gap, trimmed));
            }
        }
        if let Some((_, adj)) = best_ocr {
            mark.label = cap_som_label(&redact_secrets(&format!("{} (~{adj})", mark.label)), 120);
            continue;
        }
        // 3. Fall back to pure-Rust geometric glyph classifier (`menu`, `add`, `close`).
        if let Some(geom) = classify_icon_geometry(frame, origin, mark.rect) {
            mark.label = format!("{} ({geom})", mark.label);
        }
    }
}

/// Generates Set-of-Marks boxes/badges over `ctx.screenshot` using UIA, `ocr_regions`,
/// and either `icon_detector` or the built-in OCR-masked edge-contrast heuristic, attaching
/// `ctx.som_marks` and `ctx.sections`.
pub fn apply_som_grounding(
    ctx: &mut CompactContext,
    origin: ScreenPoint,
    ocr_regions: &[SomTextRegion],
    icon_detector: Option<&mut IconDetectSession>,
) -> usize {
    let Some(frame) = ctx.screenshot.as_ref() else {
        return 0;
    };

    let icons = match icon_detector {
        Some(det) => match det.detect(frame, origin) {
            Ok(detected) => detected,
            Err(_) => detect_edge_contrast_icons_with_ocr(frame, origin, ocr_regions, 36),
        },
        None => detect_edge_contrast_icons_with_ocr(frame, origin, ocr_regions, 36),
    };

    apply_som_grounding_with_icons(ctx, origin, ocr_regions, &icons)
}

fn put_pixel(buf: &mut [u8], fw: i32, fh: i32, x: i32, y: i32, bgra: [u8; 4]) {
    if x < 0 || y < 0 || x >= fw || y >= fh {
        return;
    }
    let idx = ((y * fw + x) * 4) as usize;
    if idx + 4 <= buf.len() {
        buf[idx..idx + 4].copy_from_slice(&bgra);
    }
}

fn fill_rect(buf: &mut [u8], fw: i32, fh: i32, rect: Rect, bgra: [u8; 4]) {
    let x0 = rect.left.clamp(0, fw) as usize;
    let x1 = rect.right.clamp(0, fw) as usize;
    let y0 = rect.top.clamp(0, fh) as usize;
    let y1 = rect.bottom.clamp(0, fh) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let row_stride = (fw as usize) * 4;
    let start_off = x0 * 4;
    let end_off = x1 * 4;
    for y in y0..y1 {
        let base = y * row_stride;
        for px in buf[base + start_off..base + end_off].chunks_exact_mut(4) {
            px.copy_from_slice(&bgra);
        }
    }
}

fn draw_rect_border(buf: &mut [u8], fw: i32, fh: i32, rect: Rect, thickness: i32, bgra: [u8; 4]) {
    let t = thickness.max(1);
    fill_rect(
        buf,
        fw,
        fh,
        Rect {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.top.saturating_add(t).min(rect.bottom),
        },
        bgra,
    );
    fill_rect(
        buf,
        fw,
        fh,
        Rect {
            left: rect.left,
            top: rect.bottom.saturating_sub(t).max(rect.top),
            right: rect.right,
            bottom: rect.bottom,
        },
        bgra,
    );
    fill_rect(
        buf,
        fw,
        fh,
        Rect {
            left: rect.left,
            top: rect.top,
            right: rect.left.saturating_add(t).min(rect.right),
            bottom: rect.bottom,
        },
        bgra,
    );
    fill_rect(
        buf,
        fw,
        fh,
        Rect {
            left: rect.right.saturating_sub(t).max(rect.left),
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        },
        bgra,
    );
}

fn draw_glyph_scaled(
    buf: &mut [u8],
    (fw, fh): (i32, i32),
    (gx, gy): (i32, i32),
    rows: [u8; 7],
    scale: i32,
    bgra: [u8; 4],
) {
    let s = scale.max(1);
    for (r, bits) in rows.iter().enumerate() {
        for c in 0..5 {
            if (bits & (1 << (4 - c))) != 0 {
                let px = gx + c * s;
                let py = gy + (r as i32) * s;
                fill_rect(
                    buf,
                    fw,
                    fh,
                    Rect {
                        left: px,
                        top: py,
                        right: px + s,
                        bottom: py + s,
                    },
                    bgra,
                );
            }
        }
    }
}

const fn digit_glyph(byte: u8) -> [u8; 7] {
    match byte {
        b'0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        b'1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        b'2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        b'3' => [0x0E, 0x11, 0x01, 0x06, 0x01, 0x11, 0x0E],
        b'4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        b'5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        b'6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        b'7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        b'8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        b'9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        _ => [0x1F, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1F],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    fn download_binary_asset_retries_503_and_rejects_truncated_content_length()
    -> Result<(), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let server = std::thread::spawn(move || {
            let responses = [
                // First request: transient 503.
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbusy"
                    .to_string(),
                // Second request: 200 OK with valid payload.
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: 16\r\nConnection: close\r\n\r\n{}",
                    "A".repeat(16)
                ),
                // Truncated test (3 attempts): always declares 100 bytes but closes after 16.
                "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n0123456789abcdef"
                    .to_string(),
                "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n0123456789abcdef"
                    .to_string(),
                "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n0123456789abcdef"
                    .to_string(),
            ];
            for resp in responses {
                if let Ok((mut sock, _)) = listener.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf);
                    let _ = sock.write_all(resp.as_bytes());
                    let _ = sock.flush();
                }
            }
        });

        let dir = std::env::temp_dir().join(format!("seadive-dl-retry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        let ok_path = dir.join("ok.onnx");
        let trunc_path = dir.join("trunc.onnx");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let url = format!("http://{addr}/model.onnx");
        let ok_res = rt.block_on(download_binary_asset(
            &url,
            &ok_path,
            16,
            "test-ok",
            &CancelToken::new(),
        ));
        assert!(
            ok_res.is_ok(),
            "expected retry on 503 to succeed: {ok_res:?}"
        );
        assert_eq!(fs::metadata(&ok_path)?.len(), 16);

        let trunc_res = rt.block_on(download_binary_asset(
            &url,
            &trunc_path,
            16,
            "test-trunc",
            &CancelToken::new(),
        ));
        assert!(trunc_res.is_err(), "truncated response must fail");
        assert!(
            !trunc_path.exists(),
            "corrupt truncated file must never be committed to dest_path"
        );

        let _ = server.join();
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
