//! On-demand Windows Graphics Capture integration for Seadive.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use seadive_core::{CapturedFrame, DesktopError, Rect, WindowId};
use seadive_windows::{pin_current_thread_to_p_cores, validate_window};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{POINT, RECT, RPC_E_CHANGED_MODE};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Resource,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY,
    DXGI_MODE_ROTATION_UNSPECIFIED, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    DXGI_OUTDUPL_MOVE_RECT, IDXGIAdapter, IDXGIDevice, IDXGIFactory1, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{IInspectable, Interface};

/// Primary monitor frame paired with DXGI dirty-region metadata when available.
#[derive(Debug, Clone)]
pub struct PrimaryMonitorFrame {
    pub frame: Arc<CapturedFrame>,
    /// Dirty screen rectangles relative to `(0, 0)` of the primary monitor.
    pub dirty_rects: Vec<Rect>,
    /// `false` when no desktop pixel content changed since the previous capture.
    pub changed: bool,
    /// `true` when pixels were read back from the GPU on this call.
    pub is_fresh: bool,
}

enum WgcCommand {
    IsSupported {
        reply: mpsc::SyncSender<bool>,
    },
    CaptureWindow {
        id: WindowId,
        timeout: Duration,
        reply: mpsc::SyncSender<Result<Arc<CapturedFrame>, DesktopError>>,
    },
    CapturePrimaryMonitor {
        timeout: Duration,
        reply: mpsc::SyncSender<Result<PrimaryMonitorFrame, DesktopError>>,
    },
}

// Keep one MTA WinRT worker thread alive for the process lifetime because `windows-rs` caches
// WinRT activation factories in process-global `FactoryCache` statics that become invalid if
// `RoUninitialize()` drops the process WinRT refcount back to zero between captures.
static WGC_WORKER: OnceLock<Result<mpsc::SyncSender<WgcCommand>, String>> = OnceLock::new();
static WGC_SUPPORTED: OnceLock<bool> = OnceLock::new();

fn cached_wgc_supported() -> bool {
    *WGC_SUPPORTED.get_or_init(|| GraphicsCaptureSession::IsSupported().unwrap_or(false))
}

fn wgc_worker() -> Result<&'static mpsc::SyncSender<WgcCommand>, DesktopError> {
    let entry = WGC_WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<WgcCommand>(16);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);

        let spawn_res = std::thread::Builder::new()
            .name("seadive-wgc".to_string())
            .spawn(move || {
                pin_current_thread_to_p_cores(true);
                // SAFETY: Initializes WinRT MTA once on this dedicated worker thread.
                let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
                if let Err(err) = init
                    && err.code() != RPC_E_CHANGED_MODE
                {
                    let _ = init_tx.send(Err(format!("RoInitialize failed: {err}")));
                    return;
                }
                let _ = init_tx.send(Ok(()));

                let mut cached_device: Option<D3dCaptureDevice> = None;
                let mut cached_interop: Option<IGraphicsCaptureItemInterop> = None;
                let mut cached_dxgi: Option<DxgiPrimarySession> = None;
                let mut cached_wgc_primary: Option<PersistentWgcPrimary> = None;
                while let Ok(cmd) = rx.recv() {
                    match cmd {
                        WgcCommand::IsSupported { reply } => {
                            let _ = reply.send(cached_wgc_supported());
                        }
                        WgcCommand::CaptureWindow { id, timeout, reply } => {
                            let _ = reply.send(
                                capture_window_on_worker(
                                    id,
                                    timeout,
                                    &mut cached_device,
                                    &mut cached_interop,
                                )
                                .map(Arc::new),
                            );
                        }
                        WgcCommand::CapturePrimaryMonitor { timeout, reply } => {
                            let _ = reply.send(capture_primary_monitor_on_worker(
                                timeout,
                                &mut cached_dxgi,
                                &mut cached_wgc_primary,
                                &mut cached_device,
                                &mut cached_interop,
                            ));
                        }
                    }
                }
            });

        if let Err(err) = spawn_res {
            return Err(format!("failed to spawn seadive-wgc worker: {err}"));
        }
        match init_rx.recv() {
            Ok(Ok(())) => Ok(tx),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("seadive-wgc worker exited before initialization".to_string()),
        }
    });

    entry
        .as_ref()
        .map_err(|reason| DesktopError::CaptureUnavailable {
            reason: reason.clone(),
        })
}

struct CaptureResources {
    item: GraphicsCaptureItem,
    closed_token: Option<i64>,
    frame_pool: Option<Direct3D11CaptureFramePool>,
    frame_token: Option<i64>,
    session: Option<GraphicsCaptureSession>,
    stopping: Arc<AtomicBool>,
}

impl Drop for CaptureResources {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(session) = self.session.take() {
            let _ = session.Close();
        }
        if let Some(pool) = self.frame_pool.take() {
            if let Some(token) = self.frame_token.take() {
                let _ = pool.RemoveFrameArrived(token);
            }
            let _ = pool.Close();
        }
        if let Some(token) = self.closed_token.take() {
            let _ = self.item.RemoveClosed(token);
        }
    }
}

/// Returns `true` when Windows Graphics Capture is supported on the current OS/session.
#[must_use]
pub fn is_capture_supported() -> bool {
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    if send_wgc_command(WgcCommand::IsSupported { reply: reply_tx }).is_err() {
        return false;
    }
    reply_rx
        .recv_timeout(Duration::from_secs(3))
        .unwrap_or(false)
}

fn await_capture_reply<T>(
    reply_rx: &mpsc::Receiver<Result<T, DesktopError>>,
    timeout: Duration,
) -> Result<T, DesktopError> {
    let guard = timeout.saturating_add(Duration::from_secs(1));
    match reply_rx.recv_timeout(guard) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(DesktopError::CaptureTimeout {
            timeout_ms: timeout.as_millis() as u64,
        }),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(DesktopError::CaptureUnavailable {
            reason: "seadive-wgc worker dropped response".to_string(),
        }),
    }
}

fn unwrap_or_clone_frame(frame: Arc<CapturedFrame>) -> CapturedFrame {
    Arc::try_unwrap(frame).unwrap_or_else(|shared| (*shared).clone())
}

fn send_wgc_command(cmd: WgcCommand) -> Result<(), DesktopError> {
    let tx = wgc_worker()?;
    match tx.try_send(cmd) {
        Ok(()) => Ok(()),
        Err(mpsc::TrySendError::Full(_)) => Err(DesktopError::CaptureUnavailable {
            reason: "seadive-wgc worker queue is full".to_string(),
        }),
        Err(mpsc::TrySendError::Disconnected(_)) => Err(DesktopError::CaptureUnavailable {
            reason: "seadive-wgc worker channel closed".to_string(),
        }),
    }
}

/// Captures a single BGRA8 frame from a specific desktop window as a shared frame buffer.
pub fn capture_window_shared(
    id: WindowId,
    timeout: Duration,
) -> Result<Arc<CapturedFrame>, DesktopError> {
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    send_wgc_command(WgcCommand::CaptureWindow {
        id,
        timeout,
        reply: reply_tx,
    })?;
    await_capture_reply(&reply_rx, timeout)
}

/// Captures a single BGRA8 frame from a specific desktop window.
pub fn capture_window(id: WindowId, timeout: Duration) -> Result<CapturedFrame, DesktopError> {
    capture_window_shared(id, timeout).map(unwrap_or_clone_frame)
}

/// Captures a single BGRA8 frame from the primary display monitor together with DXGI dirty
/// rectangles. When zero dirty/move rectangles changed, returns the cached frame immediately
/// without performing a GPU->CPU staging readback.
pub fn capture_primary_monitor_with_dirty_rects(
    timeout: Duration,
) -> Result<PrimaryMonitorFrame, DesktopError> {
    let (reply_tx, reply_rx) = mpsc::sync_channel(1);
    send_wgc_command(WgcCommand::CapturePrimaryMonitor {
        timeout,
        reply: reply_tx,
    })?;
    await_capture_reply(&reply_rx, timeout)
}

/// Captures a single BGRA8 frame from the primary display monitor as a shared frame buffer,
/// using persistent DXGI Desktop Duplication when available and persistent WGC fallback.
pub fn capture_primary_monitor_shared(
    timeout: Duration,
) -> Result<Arc<CapturedFrame>, DesktopError> {
    capture_primary_monitor_with_dirty_rects(timeout).map(|res| res.frame)
}

/// Captures a single BGRA8 frame from the primary display monitor.
pub fn capture_primary_monitor(timeout: Duration) -> Result<CapturedFrame, DesktopError> {
    capture_primary_monitor_shared(timeout).map(unwrap_or_clone_frame)
}

fn get_or_create_interop(
    cached: &mut Option<IGraphicsCaptureItemInterop>,
) -> Result<&IGraphicsCaptureItemInterop, DesktopError> {
    if cached.is_none() {
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("IGraphicsCaptureItemInterop unavailable: {e}"),
            })?;
        *cached = Some(interop);
    }
    cached
        .as_ref()
        .ok_or_else(|| DesktopError::CaptureUnavailable {
            reason: "IGraphicsCaptureItemInterop unavailable".to_string(),
        })
}

fn capture_window_on_worker(
    id: WindowId,
    timeout: Duration,
    cached_device: &mut Option<D3dCaptureDevice>,
    cached_interop: &mut Option<IGraphicsCaptureItemInterop>,
) -> Result<CapturedFrame, DesktopError> {
    let hwnd = validate_window(id)?;
    let interop = get_or_create_interop(cached_interop)?;

    // SAFETY: `hwnd` was validated by `validate_window`.
    let item: GraphicsCaptureItem =
        unsafe { interop.CreateForWindow(hwnd) }.map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("CreateForWindow({id}) failed: {e}"),
        })?;

    capture_item(item, timeout, cached_device)
}

struct DxgiReleaseGuard<'a>(&'a IDXGIOutputDuplication);

impl Drop for DxgiReleaseGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: Always balances a preceding successful `IDXGIOutputDuplication::AcquireNextFrame`.
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

struct DxgiPrimarySession {
    hmonitor: HMONITOR,
    width: u32,
    height: u32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dupl: IDXGIOutputDuplication,
    staging: Option<CachedStagingTexture>,
    last_frame: Option<Arc<CapturedFrame>>,
    dirty_buf: Vec<RECT>,
    move_buf: Vec<DXGI_OUTDUPL_MOVE_RECT>,
}

impl DxgiPrimarySession {
    fn create(hmonitor: HMONITOR) -> Result<Self, DesktopError> {
        // SAFETY: Enumerates DXGI adapters and outputs to bind D3D11 onto the exact adapter driving `hmonitor`.
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("CreateDXGIFactory1 failed: {e}"),
            })?;

        let mut adapter_idx = 0u32;
        while let Ok(adapter1) = unsafe { factory.EnumAdapters1(adapter_idx) } {
            adapter_idx += 1;
            let mut out_idx = 0u32;
            while let Ok(output) = unsafe { adapter1.EnumOutputs(out_idx) } {
                out_idx += 1;
                let Ok(desc) = (unsafe { output.GetDesc() }) else {
                    continue;
                };
                if !desc.AttachedToDesktop.as_bool() || desc.Monitor != hmonitor {
                    continue;
                }
                if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                    && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED
                {
                    return Err(DesktopError::CaptureUnavailable {
                        reason: "DXGI primary monitor rotated; falling back to WGC".to_string(),
                    });
                }

                let adapter_base: IDXGIAdapter =
                    adapter1
                        .cast()
                        .map_err(|e| DesktopError::CaptureUnavailable {
                            reason: format!("IDXGIAdapter cast failed: {e}"),
                        })?;
                let mut device = None;
                let mut context = None;
                // SAFETY: Non-null `adapter_base` requires `D3D_DRIVER_TYPE_UNKNOWN`.
                unsafe {
                    D3D11CreateDevice(
                        &adapter_base,
                        D3D_DRIVER_TYPE_UNKNOWN,
                        Default::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut device),
                        None,
                        Some(&mut context),
                    )
                }
                .map_err(|e| DesktopError::CaptureUnavailable {
                    reason: format!("DXGI D3D11CreateDevice failed: {e}"),
                })?;

                let device = device.ok_or_else(|| DesktopError::CaptureUnavailable {
                    reason: "DXGI D3D11CreateDevice returned null device".to_string(),
                })?;
                let context = context.ok_or_else(|| DesktopError::CaptureUnavailable {
                    reason: "DXGI D3D11CreateDevice returned null context".to_string(),
                })?;
                let output1: IDXGIOutput1 =
                    output
                        .cast()
                        .map_err(|e| DesktopError::CaptureUnavailable {
                            reason: format!("IDXGIOutput1 cast failed: {e}"),
                        })?;
                // SAFETY: `device` is bound to `adapter_base` owning `output1`.
                let dupl = unsafe { output1.DuplicateOutput(&device) }.map_err(|e| {
                    DesktopError::CaptureUnavailable {
                        reason: format!("DuplicateOutput failed: {e}"),
                    }
                })?;
                // SAFETY: Valid initialized `IDXGIOutputDuplication`.
                let dupl_desc = unsafe { dupl.GetDesc() };
                if dupl_desc.ModeDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                    || dupl_desc.ModeDesc.Width == 0
                    || dupl_desc.ModeDesc.Height == 0
                {
                    return Err(DesktopError::CaptureUnavailable {
                        reason: format!(
                            "unsupported DXGI surface format {:?} ({}x{}); using WGC",
                            dupl_desc.ModeDesc.Format,
                            dupl_desc.ModeDesc.Width,
                            dupl_desc.ModeDesc.Height
                        ),
                    });
                }
                return Ok(Self {
                    hmonitor,
                    width: dupl_desc.ModeDesc.Width,
                    height: dupl_desc.ModeDesc.Height,
                    device,
                    context,
                    dupl,
                    staging: None,
                    last_frame: None,
                    dirty_buf: Vec::new(),
                    move_buf: Vec::new(),
                });
            }
        }

        Err(DesktopError::CaptureUnavailable {
            reason: "primary HMONITOR not found in DXGI outputs".to_string(),
        })
    }

    /// Acquires the latest desktop surface without blocking after initial warm-up.
    /// Uses `GetFrameMoveRects` and `GetFrameDirtyRects` to skip CPU readback completely when
    /// zero desktop pixels changed and to copy only dirty regions via `CopySubresourceRegion`.
    fn acquire_latest(
        &mut self,
        initial_wait: Duration,
    ) -> Result<Option<PrimaryMonitorFrame>, DesktopError> {
        let max_attempts = if self.last_frame.is_some() { 1 } else { 3 };
        let deadline = std::time::Instant::now() + initial_wait;

        for attempt in 0..max_attempts {
            let timeout_ms = if self.last_frame.is_some() {
                0
            } else {
                let rem = deadline.saturating_duration_since(std::time::Instant::now());
                if attempt > 0 && rem.is_zero() {
                    return Ok(None);
                }
                rem.as_millis().min(20) as u32
            };

            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            // SAFETY: Valid DXGI duplication handle, stack `info`, and out param `resource`.
            let acquire_res = unsafe {
                self.dupl
                    .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
            };

            match acquire_res {
                Ok(()) => {
                    let _release_guard = DxgiReleaseGuard(&self.dupl);
                    let has_surface_image = info.LastPresentTime != 0 || info.AccumulatedFrames > 0;
                    if !has_surface_image {
                        if let Some(cached) = &self.last_frame {
                            return Ok(Some(PrimaryMonitorFrame {
                                frame: Arc::clone(cached),
                                dirty_rects: Vec::new(),
                                changed: false,
                                is_fresh: false,
                            }));
                        }
                        continue;
                    }

                    // Query DXGI metadata before touching staging VRAM / CPU RAM.
                    let (metadata_ok, move_count, dirty_rects) = read_dxgi_frame_metadata(
                        &self.dupl,
                        self.width,
                        self.height,
                        &mut self.move_buf,
                        &mut self.dirty_buf,
                        &info,
                    );
                    if let Some(cached) = &self.last_frame
                        && metadata_ok
                        && move_count == 0
                        && dirty_rects.is_empty()
                    {
                        return Ok(Some(PrimaryMonitorFrame {
                            frame: Arc::clone(cached),
                            dirty_rects: Vec::new(),
                            changed: false,
                            is_fresh: false,
                        }));
                    }

                    let res = resource.ok_or_else(|| DesktopError::CaptureUnavailable {
                        reason: "DXGI AcquireNextFrame succeeded with null resource".to_string(),
                    })?;
                    let src_tex: ID3D11Texture2D =
                        res.cast().map_err(|e| DesktopError::CaptureUnavailable {
                            reason: format!("DXGI ID3D11Texture2D cast failed: {e}"),
                        })?;

                    let full_area = (self.width as u64).saturating_mul(self.height as u64);
                    let dirty_area: u64 = dirty_rects
                        .iter()
                        .map(|r| (r.width().max(0) as u64).saturating_mul(r.height().max(0) as u64))
                        .sum();
                    let can_partial_copy = self.last_frame.is_some()
                        && self.staging.as_ref().is_some_and(|c| {
                            c.width == self.width
                                && c.height == self.height
                                && c.format == DXGI_FORMAT_B8G8R8A8_UNORM
                        })
                        && metadata_ok
                        && move_count == 0
                        && !dirty_rects.is_empty()
                        && dirty_rects.len() <= 64
                        && dirty_area.saturating_mul(10) < full_area.saturating_mul(6);

                    if can_partial_copy && let Some(prev) = self.last_frame.take() {
                        let updated = copy_dirty_regions_to_frame(
                            &self.context,
                            &self.staging,
                            &src_tex,
                            self.width,
                            self.height,
                            &dirty_rects,
                            prev,
                        )?;
                        let shared = updated;
                        self.last_frame = Some(Arc::clone(&shared));
                        return Ok(Some(PrimaryMonitorFrame {
                            frame: shared,
                            dirty_rects,
                            changed: true,
                            is_fresh: true,
                        }));
                    }

                    let frame = copy_texture_to_cpu(
                        &self.device,
                        &self.context,
                        &mut self.staging,
                        &src_tex,
                        self.width,
                        self.height,
                    )?;
                    let shared = Arc::new(frame);
                    self.last_frame = Some(Arc::clone(&shared));
                    let out_dirty = if metadata_ok && move_count == 0 && !dirty_rects.is_empty() {
                        dirty_rects
                    } else {
                        vec![Rect {
                            left: 0,
                            top: 0,
                            right: self.width as i32,
                            bottom: self.height as i32,
                        }]
                    };
                    return Ok(Some(PrimaryMonitorFrame {
                        frame: shared,
                        dirty_rects: out_dirty,
                        changed: true,
                        is_fresh: true,
                    }));
                }
                Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                    return Ok(self.last_frame.as_ref().map(|cached| PrimaryMonitorFrame {
                        frame: Arc::clone(cached),
                        dirty_rects: Vec::new(),
                        changed: false,
                        is_fresh: false,
                    }));
                }
                Err(err) => {
                    let code = err.code();
                    return Err(DesktopError::CaptureUnavailable {
                        reason: if code == DXGI_ERROR_ACCESS_LOST {
                            "DXGI_ERROR_ACCESS_LOST".to_string()
                        } else {
                            format!("DXGI AcquireNextFrame failed: {err}")
                        },
                    });
                }
            }
        }

        Ok(None)
    }
}

fn read_dxgi_frame_metadata(
    dupl: &IDXGIOutputDuplication,
    width: u32,
    height: u32,
    move_buf: &mut Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty_buf: &mut Vec<RECT>,
    info: &DXGI_OUTDUPL_FRAME_INFO,
) -> (bool, usize, Vec<Rect>) {
    let total_bytes = info.TotalMetadataBufferSize as usize;
    if total_bytes == 0 {
        return (true, 0, Vec::new());
    }

    let move_size = std::mem::size_of::<DXGI_OUTDUPL_MOVE_RECT>();
    let move_cap = (total_bytes / move_size).max(1);
    if move_buf.len() < move_cap {
        move_buf.resize(move_cap, DXGI_OUTDUPL_MOVE_RECT::default());
    }
    let mut move_bytes_required = 0u32;
    // SAFETY: `move_buf` has capacity for `move_buf.len() * move_size` bytes.
    let move_ok = unsafe {
        dupl.GetFrameMoveRects(
            (move_buf.len() * move_size) as u32,
            move_buf.as_mut_ptr(),
            &mut move_bytes_required,
        )
    }
    .is_ok();
    let move_count = if move_ok {
        (move_bytes_required as usize) / move_size
    } else {
        return (false, 0, Vec::new());
    };

    let rect_size = std::mem::size_of::<RECT>();
    let dirty_cap = (total_bytes / rect_size).max(1);
    if dirty_buf.len() < dirty_cap {
        dirty_buf.resize(dirty_cap, RECT::default());
    }
    let mut dirty_bytes_required = 0u32;
    // SAFETY: `dirty_buf` has capacity for `dirty_buf.len() * rect_size` bytes.
    let dirty_ok = unsafe {
        dupl.GetFrameDirtyRects(
            (dirty_buf.len() * rect_size) as u32,
            dirty_buf.as_mut_ptr(),
            &mut dirty_bytes_required,
        )
    }
    .is_ok();
    if !dirty_ok {
        return (false, move_count, Vec::new());
    }

    let dirty_count = (dirty_bytes_required as usize) / rect_size;
    let max_w = width as i32;
    let max_h = height as i32;
    let mut rects = Vec::with_capacity(dirty_count);
    for raw in &dirty_buf[..dirty_count.min(dirty_buf.len())] {
        let r = Rect {
            left: raw.left.clamp(0, max_w),
            top: raw.top.clamp(0, max_h),
            right: raw.right.clamp(0, max_w),
            bottom: raw.bottom.clamp(0, max_h),
        };
        if r.is_valid() {
            rects.push(r);
        }
    }
    (true, move_count, rects)
}

struct PersistentWgcPrimary {
    hmonitor: HMONITOR,
    resources: CaptureResources,
    rx: mpsc::Receiver<CaptureSignal>,
    pool_size: SizeInt32,
    last_frame: Option<Arc<CapturedFrame>>,
}

impl PersistentWgcPrimary {
    fn create(
        hmonitor: HMONITOR,
        device: &D3dCaptureDevice,
        interop: &IGraphicsCaptureItemInterop,
    ) -> Result<Self, DesktopError> {
        // SAFETY: `hmonitor` is a valid primary monitor handle.
        let item: GraphicsCaptureItem =
            unsafe { interop.CreateForMonitor(hmonitor) }.map_err(|e| {
                DesktopError::CaptureUnavailable {
                    reason: format!("CreateForMonitor failed: {e}"),
                }
            })?;
        let size = item.Size().map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("GraphicsCaptureItem::Size failed: {e}"),
        })?;
        if size.Width <= 0 || size.Height <= 0 {
            return Err(DesktopError::CaptureUnavailable {
                reason: format!(
                    "capture target has invalid size {}x{}",
                    size.Width, size.Height
                ),
            });
        }
        let stopping = Arc::new(AtomicBool::new(false));
        let mut resources = CaptureResources {
            item,
            closed_token: None,
            frame_pool: None,
            frame_token: None,
            session: None,
            stopping: Arc::clone(&stopping),
        };

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device.winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            size,
        )
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("CreateFreeThreaded failed: {e}"),
        })?;
        resources.frame_pool = Some(frame_pool);

        let (tx, rx) = mpsc::sync_channel::<CaptureSignal>(8);
        let closed_tx = tx.clone();
        let closed_stopping = Arc::clone(&stopping);
        let closed_token = resources
            .item
            .Closed(
                &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                    if !closed_stopping.load(Ordering::SeqCst) {
                        let _ = closed_tx.try_send(CaptureSignal::ItemClosed);
                    }
                    Ok(())
                }),
            )
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("GraphicsCaptureItem::Closed registration failed: {e}"),
            })?;
        resources.closed_token = Some(closed_token);

        let pool_ref =
            resources
                .frame_pool
                .as_ref()
                .ok_or_else(|| DesktopError::CaptureUnavailable {
                    reason: "WGC frame pool unexpectedly missing".to_string(),
                })?;
        let frame_stopping = Arc::clone(&stopping);
        let frame_token = pool_ref
            .FrameArrived(
                &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                    if !frame_stopping.load(Ordering::SeqCst) {
                        let _ = tx.try_send(CaptureSignal::FrameArrived);
                    }
                    Ok(())
                }),
            )
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("FrameArrived registration failed: {e}"),
            })?;
        resources.frame_token = Some(frame_token);

        let session = pool_ref
            .CreateCaptureSession(&resources.item)
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("CreateCaptureSession failed: {e}"),
            })?;
        let _ = session.SetIsBorderRequired(false);
        resources.session = Some(session);
        if let Some(sess) = &resources.session {
            sess.StartCapture()
                .map_err(|e| DesktopError::CaptureUnavailable {
                    reason: format!("StartCapture failed: {e}"),
                })?;
        }

        Ok(Self {
            hmonitor,
            resources,
            rx,
            pool_size: size,
            last_frame: None,
        })
    }

    fn capture_latest(
        &mut self,
        device: &mut D3dCaptureDevice,
        timeout: Duration,
    ) -> Result<PrimaryMonitorFrame, DesktopError> {
        while let Ok(sig) = self.rx.try_recv() {
            if matches!(sig, CaptureSignal::ItemClosed) {
                return Err(DesktopError::CaptureUnavailable {
                    reason: "persistent WGC monitor capture item closed".to_string(),
                });
            }
        }
        let pool =
            self.resources
                .frame_pool
                .as_ref()
                .ok_or_else(|| DesktopError::CaptureUnavailable {
                    reason: "persistent WGC frame pool missing".to_string(),
                })?;

        let mut latest_frame: Option<Direct3D11CaptureFrame> = None;
        while let Ok(frame) = pool.TryGetNextFrame() {
            if let Some(prev) = latest_frame.replace(frame) {
                let _ = prev.Close();
            }
        }

        if let Some(frame) = latest_frame {
            if let Ok(content_size) = frame.ContentSize()
                && content_size.Width > 0
                && content_size.Height > 0
                && (content_size.Width != self.pool_size.Width
                    || content_size.Height != self.pool_size.Height)
            {
                let _ = pool.Recreate(
                    &device.winrt_device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    2,
                    content_size,
                );
                self.pool_size = content_size;
            }
            let copied_res =
                copy_frame_to_cpu(&device.device, &device.context, &mut device.staging, &frame);
            let _ = frame.Close();
            let copied = Arc::new(copied_res?);
            let full = Rect {
                left: 0,
                top: 0,
                right: copied.width as i32,
                bottom: copied.height as i32,
            };
            self.last_frame = Some(Arc::clone(&copied));
            return Ok(PrimaryMonitorFrame {
                frame: copied,
                dirty_rects: vec![full],
                changed: true,
                is_fresh: true,
            });
        }

        if let Some(cached) = &self.last_frame {
            return Ok(PrimaryMonitorFrame {
                frame: Arc::clone(cached),
                dirty_rects: Vec::new(),
                changed: false,
                is_fresh: false,
            });
        }

        let frame = wait_for_frame(pool, &self.rx, timeout)?;
        let copied_res =
            copy_frame_to_cpu(&device.device, &device.context, &mut device.staging, &frame);
        let _ = frame.Close();
        let copied = Arc::new(copied_res?);
        let full = Rect {
            left: 0,
            top: 0,
            right: copied.width as i32,
            bottom: copied.height as i32,
        };
        self.last_frame = Some(Arc::clone(&copied));
        Ok(PrimaryMonitorFrame {
            frame: copied,
            dirty_rects: vec![full],
            changed: true,
            is_fresh: true,
        })
    }

    fn cached_last_frame(&self) -> Option<Arc<CapturedFrame>> {
        self.last_frame.as_ref().map(Arc::clone)
    }
}

fn capture_primary_monitor_on_worker(
    timeout: Duration,
    cached_dxgi: &mut Option<DxgiPrimarySession>,
    cached_wgc_primary: &mut Option<PersistentWgcPrimary>,
    cached_device: &mut Option<D3dCaptureDevice>,
    cached_interop: &mut Option<IGraphicsCaptureItemInterop>,
) -> Result<PrimaryMonitorFrame, DesktopError> {
    // SAFETY: `MonitorFromPoint` with `MONITOR_DEFAULTTOPRIMARY` returns the primary HMONITOR.
    let hmonitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
    if hmonitor.is_invalid() {
        return Err(DesktopError::CaptureUnavailable {
            reason: "primary monitor handle unavailable".to_string(),
        });
    }

    if cached_dxgi.as_ref().is_some_and(|s| s.hmonitor != hmonitor) {
        *cached_dxgi = None;
    }
    if cached_wgc_primary
        .as_ref()
        .is_some_and(|s| s.hmonitor != hmonitor)
    {
        *cached_wgc_primary = None;
    }

    // Layer 1: Try persistent DXGI Desktop Duplication (`AcquireNextFrame(0)` -> ~0.3-3ms!).
    // Back off retries when DXGI creation fails (HDR, rotated monitor, RDP, hybrid GPU).
    static DXGI_BACKOFF: Mutex<Option<(isize, Instant)>> = Mutex::new(None);
    let hmon_key = hmonitor.0 as isize;
    let dxgi_allowed = DXGI_BACKOFF
        .lock()
        .ok()
        .and_then(|g| *g)
        .is_none_or(|(key, until)| key != hmon_key || Instant::now() >= until);
    if cached_dxgi.is_none() && dxgi_allowed {
        match DxgiPrimarySession::create(hmonitor) {
            Ok(sess) => {
                *cached_dxgi = Some(sess);
                if let Ok(mut g) = DXGI_BACKOFF.lock() {
                    *g = None;
                }
            }
            Err(_) => {
                if let Ok(mut g) = DXGI_BACKOFF.lock() {
                    *g = Some((hmon_key, Instant::now() + Duration::from_secs(5)));
                }
            }
        }
    }

    if let Some(dxgi) = cached_dxgi.as_mut() {
        let initial_wait = if cached_wgc_primary
            .as_ref()
            .and_then(PersistentWgcPrimary::cached_last_frame)
            .is_some()
        {
            Duration::ZERO
        } else {
            timeout.min(Duration::from_millis(24))
        };

        match dxgi.acquire_latest(initial_wait) {
            Ok(Some(frame)) => {
                // DXGI succeeded with a fresh desktop image; drop any dormant WGC fallback
                // session so it stops capturing in the background and never serves stale frames.
                *cached_wgc_primary = None;
                return Ok(frame);
            }
            Ok(None) => {
                // Static initial desktop with zero presents yet: keep `cached_dxgi` monitoring DWM,
                // and serve immediately from persistent WGC cache if already warm.
                if let Some(cached) = cached_wgc_primary
                    .as_ref()
                    .and_then(PersistentWgcPrimary::cached_last_frame)
                {
                    return Ok(PrimaryMonitorFrame {
                        frame: cached,
                        dirty_rects: Vec::new(),
                        changed: false,
                        is_fresh: false,
                    });
                }
            }
            Err(_) => {
                // Display mode change / secure desktop / access lost: reset DXGI session,
                // back off briefly to avoid recreate thrashing, and fall back cleanly to WGC.
                *cached_dxgi = None;
                if let Ok(mut g) = DXGI_BACKOFF.lock() {
                    *g = Some((hmon_key, Instant::now() + Duration::from_secs(3)));
                }
            }
        }
    }

    // Layer 2: Persistent Windows Graphics Capture primary session (handles HDR, rotated displays,
    // initial static desktops, and secure/cross-adapter compositions without rebuilding the pool each turn).
    if !cached_wgc_supported() {
        return Err(DesktopError::CaptureUnavailable {
            reason: "Windows Graphics Capture is not supported on this system".to_string(),
        });
    }
    if cached_device.is_none() {
        *cached_device = Some(create_d3d11_device()?);
    }
    if cached_wgc_primary.is_none() {
        let device = cached_device
            .as_ref()
            .ok_or_else(|| DesktopError::CaptureUnavailable {
                reason: "D3D capture device unavailable".to_string(),
            })?;
        let interop = get_or_create_interop(cached_interop)?;
        *cached_wgc_primary = Some(PersistentWgcPrimary::create(hmonitor, device, interop)?);
    }

    let wgc_res = match (cached_wgc_primary.as_mut(), cached_device.as_mut()) {
        (Some(wgc), Some(dev)) => wgc.capture_latest(dev, timeout),
        _ => Err(DesktopError::CaptureUnavailable {
            reason: "persistent WGC primary session unavailable".to_string(),
        }),
    };
    if let Err(ref err) = wgc_res {
        *cached_wgc_primary = None;
        if !matches!(err, DesktopError::CaptureTimeout { .. }) {
            *cached_device = None;
        }
    }
    wgc_res
}

enum CaptureSignal {
    FrameArrived,
    ItemClosed,
}

struct CachedStagingTexture {
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    texture: ID3D11Texture2D,
}

struct D3dCaptureDevice {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    winrt_device: IDirect3DDevice,
    staging: Option<CachedStagingTexture>,
}

fn create_d3d11_device() -> Result<D3dCaptureDevice, DesktopError> {
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    let mut device = None;
    let mut context = None;

    // SAFETY: Standard D3D11 hardware device creation with WARP fallback.
    let res = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            flags,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    };

    if res.is_err() {
        // SAFETY: WARP software fallback when no hardware adapter is available.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("D3D11CreateDevice failed: {e}"),
        })?;
    }

    let device = device.ok_or_else(|| DesktopError::CaptureUnavailable {
        reason: "D3D11CreateDevice returned null device".to_string(),
    })?;
    let context = context.ok_or_else(|| DesktopError::CaptureUnavailable {
        reason: "D3D11CreateDevice returned null immediate context".to_string(),
    })?;

    if let Ok(multithread) = device.cast::<ID3D11Multithread>() {
        // SAFETY: Enables D3D11 runtime lock protection while `CreateFreeThreaded` accesses
        // the device concurrently from WGC's internal worker thread pool.
        unsafe {
            let _ = multithread.SetMultithreadProtected(true);
        }
    }

    let dxgi: IDXGIDevice = device
        .cast()
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("IDXGIDevice cast failed: {e}"),
        })?;
    // SAFETY: `dxgi` is a valid `IDXGIDevice`.
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }.map_err(|e| {
        DesktopError::CaptureUnavailable {
            reason: format!("CreateDirect3D11DeviceFromDXGIDevice failed: {e}"),
        }
    })?;
    let winrt_device: IDirect3DDevice =
        inspectable
            .cast()
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("IDirect3DDevice cast failed: {e}"),
            })?;

    Ok(D3dCaptureDevice {
        device,
        context,
        winrt_device,
        staging: None,
    })
}

fn capture_item(
    item: GraphicsCaptureItem,
    timeout: Duration,
    cached_device: &mut Option<D3dCaptureDevice>,
) -> Result<CapturedFrame, DesktopError> {
    if !cached_wgc_supported() {
        return Err(DesktopError::CaptureUnavailable {
            reason: "Windows Graphics Capture is not supported on this system".to_string(),
        });
    }

    if cached_device.is_none() {
        *cached_device = Some(create_d3d11_device()?);
    }
    let result = match cached_device.as_mut() {
        Some(device) => capture_item_with_device(item, timeout, device),
        None => Err(DesktopError::CaptureUnavailable {
            reason: "D3D capture device unavailable".to_string(),
        }),
    };
    if let Err(ref err) = result {
        // Keep healthy D3D device across transient timeouts or closed/zero-size windows.
        let keep_device = matches!(err, DesktopError::CaptureTimeout { .. })
            || matches!(
                err,
                DesktopError::CaptureUnavailable { reason }
                    if reason.contains("invalid size") || reason.contains("closed")
            );
        if !keep_device {
            *cached_device = None;
        }
    }
    result
}

fn capture_item_with_device(
    item: GraphicsCaptureItem,
    timeout: Duration,
    device: &mut D3dCaptureDevice,
) -> Result<CapturedFrame, DesktopError> {
    let d3d_device = device.device.clone();
    let d3d_context = device.context.clone();
    let winrt_device = &device.winrt_device;

    let size = item.Size().map_err(|e| DesktopError::CaptureUnavailable {
        reason: format!("GraphicsCaptureItem::Size failed: {e}"),
    })?;
    if size.Width <= 0 || size.Height <= 0 {
        return Err(DesktopError::CaptureUnavailable {
            reason: format!(
                "capture target has invalid size {}x{}",
                size.Width, size.Height
            ),
        });
    }
    let stopping = Arc::new(AtomicBool::new(false));
    let mut resources = CaptureResources {
        item,
        closed_token: None,
        frame_pool: None,
        frame_token: None,
        session: None,
        stopping: Arc::clone(&stopping),
    };

    let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        winrt_device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        1,
        size,
    )
    .map_err(|e| DesktopError::CaptureUnavailable {
        reason: format!("CreateFreeThreaded failed: {e}"),
    })?;
    resources.frame_pool = Some(frame_pool);

    let (tx, rx) = mpsc::sync_channel::<CaptureSignal>(4);
    let closed_tx = tx.clone();
    let closed_stopping = Arc::clone(&stopping);
    let closed_token = resources
        .item
        .Closed(
            &TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
                if !closed_stopping.load(Ordering::SeqCst) {
                    let _ = closed_tx.try_send(CaptureSignal::ItemClosed);
                }
                Ok(())
            }),
        )
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("GraphicsCaptureItem::Closed registration failed: {e}"),
        })?;
    resources.closed_token = Some(closed_token);

    let pool_ref =
        resources
            .frame_pool
            .as_ref()
            .ok_or_else(|| DesktopError::CaptureUnavailable {
                reason: "WGC frame pool unexpectedly missing".to_string(),
            })?;
    let frame_tx = tx;
    let frame_stopping = Arc::clone(&stopping);
    let frame_token = pool_ref
        .FrameArrived(
            &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                if !frame_stopping.load(Ordering::SeqCst) {
                    let _ = frame_tx.try_send(CaptureSignal::FrameArrived);
                }
                Ok(())
            }),
        )
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("FrameArrived registration failed: {e}"),
        })?;
    resources.frame_token = Some(frame_token);

    let session = pool_ref
        .CreateCaptureSession(&resources.item)
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("CreateCaptureSession failed: {e}"),
        })?;
    resources.session = Some(session);

    if let Some(session) = &resources.session {
        let _ = session.SetIsBorderRequired(false);
        session
            .StartCapture()
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("StartCapture failed: {e}"),
            })?;
    }

    let frame = wait_for_frame(
        resources
            .frame_pool
            .as_ref()
            .ok_or_else(|| DesktopError::CaptureUnavailable {
                reason: "frame pool missing".to_string(),
            })?,
        &rx,
        timeout,
    )?;

    let out = copy_frame_to_cpu(&d3d_device, &d3d_context, &mut device.staging, &frame);
    drop(frame);
    drop(resources);
    out
}

fn wait_for_frame(
    pool: &Direct3D11CaptureFramePool,
    rx: &mpsc::Receiver<CaptureSignal>,
    timeout: Duration,
) -> Result<Direct3D11CaptureFrame, DesktopError> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(DesktopError::CaptureTimeout {
                timeout_ms: timeout.as_millis() as u64,
            });
        }
        match rx.recv_timeout(remaining) {
            Ok(CaptureSignal::FrameArrived) => {
                if let Ok(frame) = pool.TryGetNextFrame() {
                    return Ok(frame);
                }
            }
            Ok(CaptureSignal::ItemClosed) => {
                return Err(DesktopError::CaptureUnavailable {
                    reason: "capture target closed before frame arrived".to_string(),
                });
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(DesktopError::CaptureTimeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err(DesktopError::CaptureUnavailable {
                    reason: "capture signal channel disconnected".to_string(),
                });
            }
        }
    }
}

fn copy_frame_to_cpu(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    cached_staging: &mut Option<CachedStagingTexture>,
    frame: &Direct3D11CaptureFrame,
) -> Result<CapturedFrame, DesktopError> {
    let content_size = frame
        .ContentSize()
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("frame ContentSize failed: {e}"),
        })?;
    let surface = frame
        .Surface()
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("frame Surface failed: {e}"),
        })?;
    let access: IDirect3DDxgiInterfaceAccess =
        surface
            .cast()
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("IDirect3DDxgiInterfaceAccess cast failed: {e}"),
            })?;

    // SAFETY: Extracts the underlying `ID3D11Texture2D` from the WinRT capture surface.
    let src_texture: ID3D11Texture2D =
        unsafe { access.GetInterface() }.map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("GetInterface<ID3D11Texture2D> failed: {e}"),
        })?;

    copy_texture_to_cpu(
        device,
        context,
        cached_staging,
        &src_texture,
        content_size.Width.max(0) as u32,
        content_size.Height.max(0) as u32,
    )
}

fn copy_dirty_regions_to_frame(
    context: &ID3D11DeviceContext,
    cached_staging: &Option<CachedStagingTexture>,
    src_texture: &ID3D11Texture2D,
    width: u32,
    height: u32,
    dirty_rects: &[Rect],
    mut prev: Arc<CapturedFrame>,
) -> Result<Arc<CapturedFrame>, DesktopError> {
    let staging = &cached_staging
        .as_ref()
        .ok_or_else(|| DesktopError::CaptureUnavailable {
            reason: "staging texture cache unexpectedly empty".to_string(),
        })?
        .texture;
    let dst_res: ID3D11Resource = staging
        .cast()
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("staging ID3D11Resource cast failed: {e}"),
        })?;
    let src_res: ID3D11Resource =
        src_texture
            .cast()
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("source ID3D11Resource cast failed: {e}"),
            })?;

    for r in dirty_rects {
        let bx = D3D11_BOX {
            left: r.left.max(0) as u32,
            top: r.top.max(0) as u32,
            front: 0,
            right: (r.right.max(0) as u32).min(width),
            bottom: (r.bottom.max(0) as u32).min(height),
            back: 1,
        };
        if bx.right > bx.left && bx.bottom > bx.top {
            // SAFETY: Clamped sub-box lies inside both `src_res` and matching `dst_res`.
            unsafe {
                context.CopySubresourceRegion(
                    &dst_res,
                    0,
                    bx.left,
                    bx.top,
                    0,
                    &src_res,
                    0,
                    Some(&bx),
                );
            }
        }
    }

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: Maps subresource 0 for CPU reading; unmapped cleanly right after copying dirty rows.
    unsafe { context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.map_err(|e| {
        DesktopError::CaptureUnavailable {
            reason: format!("Map(staging dirty) failed: {e}"),
        }
    })?;

    let row_bytes = (width as usize) * 4;
    let pitch = mapped.RowPitch as usize;
    if mapped.pData.is_null() || pitch < row_bytes {
        // SAFETY: Matches the `Map` call above.
        unsafe { context.Unmap(&dst_res, 0) };
        return Err(DesktopError::CaptureUnavailable {
            reason: "ID3D11DeviceContext::Map returned invalid dirty staging mapping".to_string(),
        });
    }

    let frame = Arc::make_mut(&mut prev);
    let expected = frame.bgra_pixels.len();
    // SAFETY: `mapped.pData` covers `height * pitch` bytes and dirty rects are clamped to `(width, height)`.
    unsafe {
        let src_base = mapped.pData.cast::<u8>();
        for r in dirty_rects {
            let x0 = (r.left.max(0) as usize).min(width as usize);
            let x1 = (r.right.max(0) as usize).min(width as usize);
            let y0 = (r.top.max(0) as usize).min(height as usize);
            let y1 = (r.bottom.max(0) as usize).min(height as usize);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let span_bytes = (x1 - x0) * 4;
            let x_byte_off = x0 * 4;
            for y in y0..y1 {
                let dst_off = y * row_bytes + x_byte_off;
                if dst_off + span_bytes <= expected {
                    let src_row = std::slice::from_raw_parts(
                        src_base.add(y * pitch + x_byte_off),
                        span_bytes,
                    );
                    frame.bgra_pixels[dst_off..dst_off + span_bytes].copy_from_slice(src_row);
                }
            }
        }
        context.Unmap(&dst_res, 0);
    }
    Ok(prev)
}

fn copy_texture_to_cpu(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    cached_staging: &mut Option<CachedStagingTexture>,
    src_texture: &ID3D11Texture2D,
    max_width: u32,
    max_height: u32,
) -> Result<CapturedFrame, DesktopError> {
    let mut src_desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: `src_desc` is stack-allocated and matches `D3D11_TEXTURE2D_DESC`.
    unsafe { src_texture.GetDesc(&mut src_desc) };

    if src_desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
        return Err(DesktopError::CaptureUnavailable {
            reason: format!("unsupported capture texture format {:?}", src_desc.Format),
        });
    }
    let copy_width = max_width.min(src_desc.Width);
    let copy_height = max_height.min(src_desc.Height);
    if copy_width == 0 || copy_height == 0 {
        return Err(DesktopError::CaptureUnavailable {
            reason: format!("captured frame has zero size {copy_width}x{copy_height}"),
        });
    }

    let staging_matches = cached_staging.as_ref().is_some_and(|c| {
        c.width == src_desc.Width && c.height == src_desc.Height && c.format == src_desc.Format
    });
    if !staging_matches {
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: src_desc.Width,
            Height: src_desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: src_desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };

        let mut staging: Option<ID3D11Texture2D> = None;
        // SAFETY: Creates a staging texture matching `src_desc` dimensions for CPU readback.
        unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }.map_err(
            |e| DesktopError::CaptureUnavailable {
                reason: format!("CreateTexture2D(staging) failed: {e}"),
            },
        )?;
        let tex = staging.ok_or_else(|| DesktopError::CaptureUnavailable {
            reason: "CreateTexture2D returned null staging texture".to_string(),
        })?;
        *cached_staging = Some(CachedStagingTexture {
            width: src_desc.Width,
            height: src_desc.Height,
            format: src_desc.Format,
            texture: tex,
        });
    }
    let staging = &cached_staging
        .as_ref()
        .ok_or_else(|| DesktopError::CaptureUnavailable {
            reason: "staging texture cache unexpectedly empty".to_string(),
        })?
        .texture;

    let dst_res: ID3D11Resource = staging
        .cast()
        .map_err(|e| DesktopError::CaptureUnavailable {
            reason: format!("staging ID3D11Resource cast failed: {e}"),
        })?;
    let src_res: ID3D11Resource =
        src_texture
            .cast()
            .map_err(|e| DesktopError::CaptureUnavailable {
                reason: format!("source ID3D11Resource cast failed: {e}"),
            })?;

    // SAFETY: Copies GPU capture surface into CPU-readable staging texture on `context`.
    unsafe { context.CopyResource(&dst_res, &src_res) };

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: Maps subresource 0 for CPU reading; unmapped cleanly right after pixel copy.
    unsafe { context.Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.map_err(|e| {
        DesktopError::CaptureUnavailable {
            reason: format!("Map(staging) failed: {e}"),
        }
    })?;

    let row_bytes =
        (copy_width as usize)
            .checked_mul(4)
            .ok_or_else(|| DesktopError::CaptureUnavailable {
                reason: "capture row byte width overflow".to_string(),
            })?;
    let total_bytes = row_bytes.checked_mul(copy_height as usize).ok_or_else(|| {
        DesktopError::CaptureUnavailable {
            reason: "capture frame byte size overflow".to_string(),
        }
    })?;
    if mapped.pData.is_null() {
        // SAFETY: Matches the `Map` call above.
        unsafe { context.Unmap(&dst_res, 0) };
        return Err(DesktopError::CaptureUnavailable {
            reason: "ID3D11DeviceContext::Map returned null pData".to_string(),
        });
    }
    let pitch = mapped.RowPitch as usize;
    if pitch < row_bytes {
        // SAFETY: Unmaps subresource 0 before returning an error.
        unsafe { context.Unmap(&dst_res, 0) };
        return Err(DesktopError::CaptureUnavailable {
            reason: format!("mapped row pitch {pitch} smaller than row bytes {row_bytes}"),
        });
    }

    let mut bgra_pixels = Vec::with_capacity(total_bytes);
    // SAFETY: `mapped.pData` is non-null and points to at least `src_desc.Height * mapped.RowPitch` bytes.
    unsafe {
        let src_base = mapped.pData.cast::<u8>();
        if pitch == row_bytes {
            let src_all = std::slice::from_raw_parts(src_base, total_bytes);
            bgra_pixels.extend_from_slice(src_all);
        } else {
            for y in 0..(copy_height as usize) {
                let src_row = std::slice::from_raw_parts(src_base.add(y * pitch), row_bytes);
                bgra_pixels.extend_from_slice(src_row);
            }
        }
    }

    // SAFETY: Matches the `Map` call above.
    unsafe { context.Unmap(&dst_res, 0) };

    Ok(CapturedFrame {
        width: copy_width,
        height: copy_height,
        bgra_pixels,
    })
}
