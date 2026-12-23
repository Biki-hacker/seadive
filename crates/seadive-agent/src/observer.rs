use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::error::AgentError;
use crate::helpers::is_host_terminal_or_desktop;
use crate::overlay::ObserveStageTimings;
use seadive_browser::{BrowserDomSnapshot, inspect_active_browser_dom};
use seadive_capture::{capture_primary_monitor_with_dirty_rects, capture_window};
use seadive_core::{CapturedFrame, FailureClass, Rect, ScreenPoint, WindowInfo};
use seadive_intelligence::{
    CompactBrowserContext, CompactBrowserElement, CompactContext, IconDetectSession,
    ObservationPlan, SomTextRegion, compute_som_grounding_on_frame,
    detect_edge_contrast_icons_with_ocr, downscale_frame_for_vlm, paint_som_marks_scaled_in_place,
    recommended_cpu_threads, resolve_icon_detect_model_path,
};
use seadive_perception::{DesktopObservation, observe_desktop};
use seadive_runtime::{CancelToken, RuntimeError};
use seadive_windows::{
    UiaClient, active_window, enable_per_monitor_v2_dpi, enumerate_windows,
    is_tcp_port_listening_local, recognize_frame_text_shared, window_capture_origin,
};

/// Snapshot captured prior to each planning turn in [`Orchestrator::execute_interactive_task`].
#[derive(Debug, Clone)]
pub struct TurnSnapshot {
    pub observation: DesktopObservation,
    pub browser: Option<BrowserDomSnapshot>,
    pub screenshot: Option<CapturedFrame>,
    pub frame_origin: ScreenPoint,
}

/// Observation provider supplying fresh desktop/browser/vision state each turn.
pub trait LoopObserver: Send + Sync {
    fn observe<'a>(
        &'a self,
        turn: usize,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>>;

    /// Returns an optional cloned [`UiaClient`] handle for reusing COM/UIA connections across helpers.
    fn uia_client(&self) -> Option<UiaClient> {
        None
    }

    /// Returns whether automatic/on-demand screenshots are enabled by the user toggle.
    fn vision_enabled(&self) -> bool {
        true
    }

    /// Observes the desktop/browser with explicit DOM-first and `needs_vision` screenshot control.
    fn observe_with_options<'a>(
        &'a self,
        turn: usize,
        force_vision: bool,
        prefer_dom: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        let _ = (force_vision, prefer_dom);
        self.observe(turn, cancel)
    }

    /// Observes desktop/browser state with optional full-monitor capture (e.g. verifying topmost screen overlays).
    fn observe_for_verification<'a>(
        &'a self,
        turn: usize,
        force_vision: bool,
        prefer_dom: bool,
        full_screen: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        let _ = full_screen;
        self.observe_with_options(turn, force_vision, prefer_dom, cancel)
    }

    /// Observes desktop/browser state trimmed by a precomputed Turn-0 [`ObservationPlan`].
    #[allow(clippy::too_many_arguments)]
    fn observe_with_plan<'a>(
        &'a self,
        turn: usize,
        plan: &ObservationPlan,
        force_vision: bool,
        prefer_dom: bool,
        full_screen: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        let _ = plan;
        self.observe_for_verification(turn, force_vision, prefer_dom, full_screen, cancel)
    }

    /// Returns and clears read-only stage timings from the most recent observe call, if supported.
    fn take_last_observe_timings(&self) -> Option<ObserveStageTimings> {
        None
    }
}

/// Enriches `ctx` with CPU-only Set-of-Marks tags and UI sections using built-in Windows OCR and optional `icon_detect`.
pub fn enrich_context_with_som(
    ctx: &mut CompactContext,
    frame_origin: ScreenPoint,
    data_dir: Option<&Path>,
    icon_session: &mut Option<IconDetectSession>,
) -> usize {
    let Some(frame) = ctx.screenshot.take() else {
        return 0;
    };
    let shared = Arc::new(frame);
    let count =
        enrich_context_with_som_shared(ctx, &shared, frame_origin, data_dir, icon_session, &[]);
    let mut owned = Arc::try_unwrap(shared).unwrap_or_else(|s| (*s).clone());
    if !ctx.som_marks.is_empty() {
        paint_som_marks_scaled_in_place(&mut owned, frame_origin, &ctx.som_marks, 1.0, 1.0);
    }
    ctx.screenshot = Some(owned);
    count
}

/// Computes SoM marks & UI sections at native resolution, downscales oversized frames to
/// `max_long_edge`, and paints crisp SoM badges once onto the downscaled frame.
pub fn enrich_context_with_som_and_scale(
    ctx: &mut CompactContext,
    frame_origin: ScreenPoint,
    data_dir: Option<&Path>,
    icon_session: &mut Option<IconDetectSession>,
    max_long_edge: u32,
) -> (usize, f64, f64) {
    let Some(frame) = ctx.screenshot.take() else {
        return (0, 1.0, 1.0);
    };
    let shared = Arc::new(frame);
    let count =
        enrich_context_with_som_shared(ctx, &shared, frame_origin, data_dir, icon_session, &[]);
    let (mut scaled, sx, sy) = downscale_frame_for_vlm(&shared, max_long_edge);
    if !ctx.som_marks.is_empty() {
        paint_som_marks_scaled_in_place(&mut scaled, frame_origin, &ctx.som_marks, sx, sy);
    }
    ctx.screenshot = Some(scaled);
    (count, sx, sy)
}

static ICON_DETECT_CACHE: OnceLock<Mutex<Option<(PathBuf, IconDetectSession)>>> = OnceLock::new();

pub(crate) fn enrich_context_with_som_shared(
    ctx: &mut CompactContext,
    frame: &Arc<CapturedFrame>,
    frame_origin: ScreenPoint,
    data_dir: Option<&Path>,
    icon_session: &mut Option<IconDetectSession>,
    cached_icon_labels: &[(u64, String)],
) -> usize {
    enrich_context_with_som_shared_timed(
        ctx,
        frame,
        frame_origin,
        data_dir,
        icon_session,
        cached_icon_labels,
    )
    .0
}

pub(crate) fn enrich_context_with_som_shared_timed(
    ctx: &mut CompactContext,
    frame: &Arc<CapturedFrame>,
    frame_origin: ScreenPoint,
    data_dir: Option<&Path>,
    _icon_session: &mut Option<IconDetectSession>,
    cached_icon_labels: &[(u64, String)],
) -> (usize, u64, u64) {
    let model_path = resolve_icon_detect_model_path(data_dir);
    let cache = ICON_DETECT_CACHE.get_or_init(|| Mutex::new(None));
    let mut cache_guard = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if model_path.is_file() && cache_guard.as_ref().is_none_or(|(p, _)| p != &model_path) {
        match IconDetectSession::load(&model_path, recommended_cpu_threads()) {
            Ok(sess) => *cache_guard = Some((model_path.clone(), sess)),
            Err(err) => {
                tracing::warn!("failed loading optional icon_detect ONNX model: {err}");
            }
        }
    }

    // When ONNX `icon_detect` is cached, run Windows OCR and ONNX concurrently without cloning pixels;
    // otherwise pass shared OCR results into the OCR-masked pure-Rust icon fallback.
    let (ocr_regions, icons, ocr_ms, icon_detect_ms) = if let Some((_, det)) = cache_guard.as_mut()
    {
        std::thread::scope(|scope| {
            let ocr_handle = scope.spawn(|| {
                let t0 = std::time::Instant::now();
                let text_lines = match recognize_frame_text_shared(frame, frame_origin) {
                    Ok(lines) => lines,
                    Err(err) => {
                        tracing::warn!("Windows OCR failed during SoM enrichment: {err}");
                        Vec::new()
                    }
                };
                let elapsed = t0.elapsed().as_millis() as u64;
                let regions = text_lines
                    .into_iter()
                    .map(|line| SomTextRegion {
                        text: line.text,
                        rect: line.rect,
                    })
                    .collect::<Vec<_>>();
                (regions, elapsed)
            });
            let icon_t0 = std::time::Instant::now();
            let onnx_res = det.detect(frame, frame_origin);
            let mut icon_elapsed = icon_t0.elapsed().as_millis() as u64;
            let (ocr, ocr_elapsed) = ocr_handle.join().unwrap_or_default();
            let icons = match onnx_res {
                Ok(detected) => detected,
                Err(err) => {
                    tracing::warn!(
                        "icon_detect ONNX inference failed, falling back to edge heuristic: {err}"
                    );
                    let fb_t0 = std::time::Instant::now();
                    let fb = detect_edge_contrast_icons_with_ocr(frame, frame_origin, &ocr, 36);
                    icon_elapsed = icon_elapsed.saturating_add(fb_t0.elapsed().as_millis() as u64);
                    fb
                }
            };
            (ocr, icons, ocr_elapsed, icon_elapsed)
        })
    } else {
        let ocr_t0 = std::time::Instant::now();
        let text_lines = match recognize_frame_text_shared(frame, frame_origin) {
            Ok(lines) => lines,
            Err(err) => {
                tracing::warn!("Windows OCR failed during SoM enrichment: {err}");
                Vec::new()
            }
        };
        let ocr_elapsed = ocr_t0.elapsed().as_millis() as u64;
        let ocr = text_lines
            .into_iter()
            .map(|line| SomTextRegion {
                text: line.text,
                rect: line.rect,
            })
            .collect::<Vec<_>>();
        let icon_t0 = std::time::Instant::now();
        let icons = detect_edge_contrast_icons_with_ocr(frame, frame_origin, &ocr, 36);
        let icon_elapsed = icon_t0.elapsed().as_millis() as u64;
        (ocr, icons, ocr_elapsed, icon_elapsed)
    };
    drop(cache_guard);

    let count = compute_som_grounding_on_frame(
        ctx,
        frame,
        frame_origin,
        &ocr_regions,
        &icons,
        cached_icon_labels,
    );
    (count, ocr_ms, icon_detect_ms)
}

/// Live Windows UIA + on-demand WGC vision + loopback CDP browser DOM observer.
#[derive(Clone)]
pub struct DesktopLoopObserver {
    uia: UiaClient,
    tree_depth: usize,
    max_uia_nodes: usize,
    cdp_port: Option<u16>,
    max_dom_elements: usize,
    vision: Arc<AtomicBool>,
    last_timings: Arc<Mutex<Option<ObserveStageTimings>>>,
}

impl DesktopLoopObserver {
    /// Connects a live UI Automation observer optionally polling CDP DOM and capturing vision frames.
    pub fn connect(cdp_port: Option<u16>, vision: bool) -> Result<Self, AgentError> {
        Self::connect_with_vision_flag(cdp_port, Arc::new(AtomicBool::new(vision)))
    }

    /// Connects with a shared live vision toggle so UI hotkeys can enable/disable capture mid-task.
    pub fn connect_with_vision_flag(
        cdp_port: Option<u16>,
        vision: Arc<AtomicBool>,
    ) -> Result<Self, AgentError> {
        enable_per_monitor_v2_dpi();
        Ok(Self {
            uia: UiaClient::connect()?,
            tree_depth: 14,
            max_uia_nodes: 140,
            cdp_port,
            max_dom_elements: 96,
            vision,
            last_timings: Arc::new(Mutex::new(None)),
        })
    }
}

fn is_chromium_process(process_name: Option<&str>) -> bool {
    process_name.is_some_and(|p| {
        let lower = p.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "chrome.exe"
                | "msedge.exe"
                | "brave.exe"
                | "chromium.exe"
                | "opera.exe"
                | "vivaldi.exe"
                | "arc.exe"
                | "thorium.exe"
        )
    })
}

fn is_browser_window_match(win: &WindowInfo, br: &BrowserDomSnapshot) -> bool {
    let proc_match = is_chromium_process(win.process_name.as_deref());
    let br_title = br.title.trim().to_ascii_lowercase();
    let title_match = !br_title.is_empty() && win.title.to_ascii_lowercase().contains(&br_title);
    proc_match && title_match
}

fn empty_turn_snapshot(windows: Vec<WindowInfo>) -> TurnSnapshot {
    let active_window = windows.iter().find(|w| w.is_foreground).cloned();
    let target_window = active_window.clone();
    TurnSnapshot {
        observation: DesktopObservation {
            active_window,
            target_window,
            windows,
            focused_element: None,
            tree: Vec::new(),
            uia_error: None,
            capture: None,
            timestamp_ms: 0,
        },
        browser: None,
        screenshot: None,
        frame_origin: ScreenPoint { x: 0, y: 0 },
    }
}

fn crop_frame_to_rect(frame: &CapturedFrame, rect: Rect) -> Option<(CapturedFrame, ScreenPoint)> {
    if !rect.is_valid()
        || frame.width == 0
        || frame.height == 0
        || frame.bgra_pixels.len() != CapturedFrame::expected_len(frame.width, frame.height)
    {
        return None;
    }
    let fw = frame.width as i32;
    let fh = frame.height as i32;
    let x0 = rect.left.clamp(0, fw);
    let y0 = rect.top.clamp(0, fh);
    let x1 = rect.right.clamp(0, fw);
    let y1 = rect.bottom.clamp(0, fh);
    let cw = x1 - x0;
    let ch = y1 - y0;
    if cw < 64 || ch < 64 {
        return None;
    }
    if i64::from(cw) * i64::from(ch) * 10 >= i64::from(fw) * i64::from(fh) * 9 {
        return None;
    }
    let cw_u = cw as u32;
    let ch_u = ch as u32;
    let mut dst = Vec::with_capacity(CapturedFrame::expected_len(cw_u, ch_u));
    let stride = (frame.width as usize) * 4;
    let row_bytes = (cw as usize) * 4;
    let x_off = (x0 as usize) * 4;
    for y in (y0 as usize)..(y1 as usize) {
        let start = y * stride + x_off;
        dst.extend_from_slice(&frame.bgra_pixels[start..start + row_bytes]);
    }
    Some((
        CapturedFrame {
            width: cw_u,
            height: ch_u,
            bgra_pixels: dst,
        },
        ScreenPoint { x: x0, y: y0 },
    ))
}

struct CaptureAttemptMeta {
    frame: Option<CapturedFrame>,
    origin: ScreenPoint,
    capture_ms: u64,
    backend: &'static str,
    dirty_rects_count: usize,
}

fn capture_observer_target_frame(
    target: Option<&WindowInfo>,
    prefer_full_monitor: bool,
) -> CaptureAttemptMeta {
    let cap_started = std::time::Instant::now();
    // Check target monitor bounds BEFORE capturing the primary monitor so secondary-monitor
    // windows go straight to `capture_window` without wasting a full primary grab.
    if !prefer_full_monitor
        && let Some(win) = target
        && !is_host_terminal_or_desktop(win)
    {
        let prim = seadive_windows::primary_monitor_rect();
        let on_primary = prim.is_valid()
            && win.rect.left >= prim.left.saturating_sub(24)
            && win.rect.top >= prim.top.saturating_sub(24)
            && win.rect.right <= prim.right.saturating_add(24)
            && win.rect.bottom <= prim.bottom.saturating_add(24);
        if !on_primary {
            if let Ok(frame) = capture_window(win.id, Duration::from_secs(3)) {
                let origin = window_capture_origin(win.id).unwrap_or(ScreenPoint {
                    x: win.rect.left,
                    y: win.rect.top,
                });
                return CaptureAttemptMeta {
                    frame: Some(frame),
                    origin,
                    capture_ms: cap_started.elapsed().as_millis() as u64,
                    backend: "WGC",
                    dirty_rects_count: 0,
                };
            }
        }
    }
    // Capture the primary monitor when full-screen verification or desktop/terminal is needed;
    // when working in a single window on the primary monitor, crop tightly to `win.rect` so upload
    // size drops while keeping 1:1 physical screen coordinates without DWM shadow border drift.
    if let Ok(pmf) = capture_primary_monitor_with_dirty_rects(Duration::from_secs(3)) {
        let dirty_rects_count = pmf.dirty_rects.len();
        let backend = if dirty_rects_count > 0 || !pmf.changed {
            "DXGI"
        } else {
            "DXGI/WGC"
        };
        let capture_ms = cap_started.elapsed().as_millis() as u64;
        let primary = pmf.frame;
        if prefer_full_monitor || target.is_none_or(is_host_terminal_or_desktop) {
            return CaptureAttemptMeta {
                frame: Some(Arc::try_unwrap(primary).unwrap_or_else(|p| (*p).clone())),
                origin: ScreenPoint { x: 0, y: 0 },
                capture_ms,
                backend,
                dirty_rects_count,
            };
        }
        if let Some(win) = target {
            let pw = primary.width as i32;
            let ph = primary.height as i32;
            let on_primary_monitor = win.rect.left >= -24
                && win.rect.top >= -24
                && win.rect.right <= pw.saturating_add(24)
                && win.rect.bottom <= ph.saturating_add(24);
            if on_primary_monitor {
                if let Some((cropped, origin)) = crop_frame_to_rect(&primary, win.rect) {
                    return CaptureAttemptMeta {
                        frame: Some(cropped),
                        origin,
                        capture_ms,
                        backend,
                        dirty_rects_count,
                    };
                }
                return CaptureAttemptMeta {
                    frame: Some(Arc::try_unwrap(primary).unwrap_or_else(|p| (*p).clone())),
                    origin: ScreenPoint { x: 0, y: 0 },
                    capture_ms,
                    backend,
                    dirty_rects_count,
                };
            }
        }
    }
    if let Some(win) = target
        && let Ok(frame) = capture_window(win.id, Duration::from_secs(3))
    {
        let origin = window_capture_origin(win.id).unwrap_or(ScreenPoint {
            x: win.rect.left,
            y: win.rect.top,
        });
        return CaptureAttemptMeta {
            frame: Some(frame),
            origin,
            capture_ms: cap_started.elapsed().as_millis() as u64,
            backend: "WGC",
            dirty_rects_count: 0,
        };
    }
    CaptureAttemptMeta {
        frame: None,
        origin: ScreenPoint { x: 0, y: 0 },
        capture_ms: cap_started.elapsed().as_millis() as u64,
        backend: "Skipped",
        dirty_rects_count: 0,
    }
}

impl DesktopLoopObserver {
    fn observe_internal<'a>(
        &'a self,
        plan: Option<ObservationPlan>,
        force_vision: bool,
        prefer_dom: bool,
        full_screen: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        let uia = self.uia.clone();
        let depth = self.tree_depth;
        let max_nodes = self.max_uia_nodes;
        let cdp_port = self.cdp_port;
        let max_dom = self.max_dom_elements;
        let vision = self.vision.load(Ordering::Acquire);
        let last_timings = Arc::clone(&self.last_timings);

        Box::pin(async move {
            let obs_started = std::time::Instant::now();
            if cancel.is_cancelled() {
                return Err(AgentError::Runtime(RuntimeError::Cancelled));
            }
            if let Some(ref p) = plan
                && p.skip_observe
                && !force_vision
            {
                if let Ok(mut slot) = last_timings.lock() {
                    *slot = Some(ObserveStageTimings {
                        total_observe_ms: obs_started.elapsed().as_millis() as u64,
                        capture_backend: "Skipped".to_string(),
                        ..Default::default()
                    });
                }
                return Ok(empty_turn_snapshot(Vec::new()));
            }
            if let Some(ref p) = plan
                && p.windows_only
                && !force_vision
            {
                let windows =
                    tokio::task::spawn_blocking(|| enumerate_windows().unwrap_or_default())
                        .await
                        .unwrap_or_default();
                // Only probe loopback CDP when a local TCP socket is actually listening
                // (avoids Windows' ~2s closed-port TCP SYN refusal wait).
                if p.need_cdp
                    && let Some(port) = cdp_port.filter(|&port| port > 0)
                    && is_tcp_port_listening_local(port)
                {
                    let cdp_t0 = std::time::Instant::now();
                    let browser = match inspect_active_browser_dom(
                        port,
                        max_dom,
                        Duration::from_millis(450),
                        cancel,
                    )
                    .await
                    {
                        Ok(snap) => Some(snap),
                        Err(seadive_browser::BrowserError::Cancelled) => {
                            return Err(AgentError::Runtime(RuntimeError::Cancelled));
                        }
                        Err(err) => {
                            tracing::debug!(port, "CDP DOM probe failed: {err}");
                            None
                        }
                    };
                    let cdp_ms = cdp_t0.elapsed().as_millis() as u64;
                    let cdp_nodes_count = browser.as_ref().map_or(0, |b| b.elements.len());
                    if let Ok(mut slot) = last_timings.lock() {
                        *slot = Some(ObserveStageTimings {
                            total_observe_ms: obs_started.elapsed().as_millis() as u64,
                            capture_backend: "Skipped".to_string(),
                            cdp_ms,
                            cdp_nodes_count,
                            ..Default::default()
                        });
                    }
                    let mut snap = empty_turn_snapshot(windows);
                    snap.browser = browser;
                    return Ok(snap);
                }
                if let Ok(mut slot) = last_timings.lock() {
                    *slot = Some(ObserveStageTimings {
                        total_observe_ms: obs_started.elapsed().as_millis() as u64,
                        capture_backend: "Skipped".to_string(),
                        ..Default::default()
                    });
                }
                return Ok(empty_turn_snapshot(windows));
            }

            let want_cdp = plan.as_ref().is_none_or(|p| p.need_cdp);
            let want_vision =
                vision && (force_vision || plan.as_ref().is_none_or(|p| p.need_vision));
            // Fast Win32 TCP listener table check (<0.1ms): skips CDP completely when the port
            // isn't listening even if a browser is open without `--remote-debugging-port`.
            let active_cdp_port = cdp_port
                .filter(|&port| port > 0)
                .filter(|&port| want_cdp && is_tcp_port_listening_local(port));
            let (observation, browser, cap_meta, uia_ms, cdp_ms) = match active_cdp_port {
                Some(port) => {
                    // Run CDP DOM inspection and desktop UIA/window enumeration concurrently,
                    // then capture WGC only when DOM does not suppress vision.
                    let browser_fut = async move {
                        let t0 = std::time::Instant::now();
                        let res = inspect_active_browser_dom(
                            port,
                            max_dom,
                            Duration::from_millis(600),
                            cancel,
                        )
                        .await;
                        let elapsed = t0.elapsed().as_millis() as u64;
                        match res {
                            Ok(snap) => Ok((Some(snap), elapsed)),
                            Err(seadive_browser::BrowserError::Cancelled) => {
                                Err(AgentError::Runtime(RuntimeError::Cancelled))
                            }
                            Err(err) => {
                                tracing::debug!(port, "CDP DOM inspection failed: {err}");
                                Ok((None, elapsed))
                            }
                        }
                    };
                    let obs_fut = tokio::task::spawn_blocking(move || {
                        let t0 = std::time::Instant::now();
                        let res = observe_desktop(&uia, None, depth, max_nodes, None);
                        (res, t0.elapsed().as_millis() as u64)
                    });
                    let (browser_res, obs_res) = tokio::join!(browser_fut, obs_fut);
                    let (browser, cdp_ms) = browser_res?;
                    let (obs_inner, uia_ms) = obs_res.map_err(|e| AgentError::Failure {
                        class: FailureClass::Fatal,
                        detail: format!("observer task panicked: {e}"),
                    })?;
                    let obs = obs_inner?;

                    let has_usable_dom = browser.as_ref().is_some_and(|br| {
                        !br.elements.is_empty()
                            || br.page_state.as_deref().is_some_and(|s| !s.is_empty())
                    });
                    let browser_foreground = browser.as_ref().is_some_and(|br| {
                        obs.target_window
                            .as_ref()
                            .is_some_and(|w| is_browser_window_match(w, br))
                    });
                    let suppress_vision_for_dom =
                        !force_vision && has_usable_dom && (prefer_dom || browser_foreground);

                    let cap_meta = if want_vision && !suppress_vision_for_dom {
                        let capture_target = if force_vision {
                            browser
                                .as_ref()
                                .and_then(|br| {
                                    obs.target_window
                                        .as_ref()
                                        .filter(|w| is_browser_window_match(w, br))
                                        .or_else(|| {
                                            obs.windows.iter().find(|w| {
                                                !w.is_minimized && is_browser_window_match(w, br)
                                            })
                                        })
                                })
                                .or(obs.target_window.as_ref())
                        } else {
                            obs.target_window.as_ref()
                        }
                        .cloned();

                        tokio::task::spawn_blocking(move || {
                            capture_observer_target_frame(capture_target.as_ref(), full_screen)
                        })
                        .await
                        .map_err(|e| AgentError::Failure {
                            class: FailureClass::Fatal,
                            detail: format!("capture task panicked: {e}"),
                        })?
                    } else {
                        CaptureAttemptMeta {
                            frame: None,
                            origin: ScreenPoint { x: 0, y: 0 },
                            capture_ms: 0,
                            backend: "Skipped",
                            dirty_rects_count: 0,
                        }
                    };
                    (obs, browser, cap_meta, uia_ms, cdp_ms)
                }
                None => {
                    // Without a CDP endpoint, UIA tree + WGC capture run concurrently in one scope.
                    let (obs, cap_meta, uia_ms) = tokio::task::spawn_blocking(move || {
                        if !want_vision {
                            let t0 = std::time::Instant::now();
                            let res = observe_desktop(&uia, None, depth, max_nodes, None);
                            let uia_ms = t0.elapsed().as_millis() as u64;
                            return res.map(|obs| {
                                (
                                    obs,
                                    CaptureAttemptMeta {
                                        frame: None,
                                        origin: ScreenPoint { x: 0, y: 0 },
                                        capture_ms: 0,
                                        backend: "Skipped",
                                        dirty_rects_count: 0,
                                    },
                                    uia_ms,
                                )
                            });
                        }
                        let fg_win = active_window().ok();
                        std::thread::scope(|scope| {
                            let target = fg_win.as_ref();
                            let cap_handle = scope
                                .spawn(move || capture_observer_target_frame(target, full_screen));
                            let t0 = std::time::Instant::now();
                            let obs_res = observe_desktop(&uia, None, depth, max_nodes, None);
                            let uia_ms = t0.elapsed().as_millis() as u64;
                            let cap_res = cap_handle.join().unwrap_or(CaptureAttemptMeta {
                                frame: None,
                                origin: ScreenPoint { x: 0, y: 0 },
                                capture_ms: 0,
                                backend: "Skipped",
                                dirty_rects_count: 0,
                            });
                            obs_res.map(|obs| (obs, cap_res, uia_ms))
                        })
                    })
                    .await
                    .map_err(|e| AgentError::Failure {
                        class: FailureClass::Fatal,
                        detail: format!("observer task panicked: {e}"),
                    })??;
                    (obs, None, cap_meta, uia_ms, 0)
                }
            };

            if let Ok(mut slot) = last_timings.lock() {
                *slot = Some(ObserveStageTimings {
                    total_observe_ms: obs_started.elapsed().as_millis() as u64,
                    capture_ms: cap_meta.capture_ms,
                    capture_backend: cap_meta.backend.to_string(),
                    dirty_rects_count: cap_meta.dirty_rects_count,
                    uia_ms,
                    uia_nodes_count: observation.tree.len(),
                    cdp_ms,
                    cdp_nodes_count: browser.as_ref().map_or(0, |b| b.elements.len()),
                    ..Default::default()
                });
            }

            Ok(TurnSnapshot {
                observation,
                browser,
                screenshot: cap_meta.frame,
                frame_origin: cap_meta.origin,
            })
        })
    }
}

impl LoopObserver for DesktopLoopObserver {
    fn uia_client(&self) -> Option<UiaClient> {
        Some(self.uia.clone())
    }

    fn vision_enabled(&self) -> bool {
        self.vision.load(Ordering::Acquire)
    }

    fn observe<'a>(
        &'a self,
        _turn: usize,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        self.observe_internal(None, false, false, false, cancel)
    }

    fn observe_with_options<'a>(
        &'a self,
        _turn: usize,
        force_vision: bool,
        prefer_dom: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        self.observe_internal(None, force_vision, prefer_dom, false, cancel)
    }

    fn observe_for_verification<'a>(
        &'a self,
        _turn: usize,
        force_vision: bool,
        prefer_dom: bool,
        full_screen: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        self.observe_internal(None, force_vision, prefer_dom, full_screen, cancel)
    }

    fn observe_with_plan<'a>(
        &'a self,
        _turn: usize,
        plan: &ObservationPlan,
        force_vision: bool,
        prefer_dom: bool,
        full_screen: bool,
        cancel: &'a CancelToken,
    ) -> Pin<Box<dyn Future<Output = Result<TurnSnapshot, AgentError>> + Send + 'a>> {
        self.observe_internal(
            Some(plan.clone()),
            force_vision,
            prefer_dom,
            full_screen,
            cancel,
        )
    }

    fn take_last_observe_timings(&self) -> Option<ObserveStageTimings> {
        self.last_timings.lock().ok()?.take()
    }
}

/// Converts a live [`BrowserDomSnapshot`] into a redacted [`CompactBrowserContext`].
#[must_use]
pub fn to_compact_browser(snapshot: &BrowserDomSnapshot) -> CompactBrowserContext {
    CompactBrowserContext {
        port: snapshot.port,
        target_id: snapshot.target_id.clone(),
        title: snapshot.title.clone(),
        url: snapshot.url.clone(),
        page_state: snapshot.page_state.clone(),
        elements: snapshot
            .elements
            .iter()
            .map(|e| CompactBrowserElement {
                id: None,
                selector: e.selector.clone(),
                tag: e.tag.clone(),
                role: e.role.clone(),
                label: e.label.clone(),
                text: e.text.clone(),
                input_type: e.input_type.clone(),
            })
            .collect(),
    }
}

/// Resolves a writable local Chrome profile directory for persistent CDP sessions.
#[must_use]
pub fn default_chrome_profile_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|local| PathBuf::from(local).join("Seadive").join("chrome-profile"))
}
