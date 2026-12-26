//! Native Windows desktop integration: DPI, window inspection, and UI Automation.

pub mod abort;
pub mod apps;
pub mod audio;
pub mod clipboard;
pub mod cpu;
pub mod credentials;
pub mod cursor;
pub mod dpapi;
pub mod dpi;
pub mod drives;
pub mod dwm;
pub mod image;
pub mod metrics;
pub mod mmap;
pub mod net;
pub mod notch;
pub mod ocr;
pub mod overlay;
pub mod uia;
pub mod window;

pub use abort::{DoubleEscTracker, EscAbortGuard};
pub use apps::{
    BrowserInstallation, StartAppEntry, activate_start_app, detect_default_browser,
    extract_executable_from_command, is_uri_scheme_registered, jaro_winkler,
    list_installed_browsers, list_installed_browsers_shared, list_start_apps,
    list_start_apps_shared, match_installed_start_app, match_start_app, resolve_app_path_registry,
    resolve_browser_executable, resolve_direct_start_app_executable,
    resolve_known_folder_executable, shell_open_target, suggest_start_apps,
    sync_installed_app_version, warm_shell_caches,
};
pub use audio::{MicRecorder, encode_pcm16_wav, microphone_device_count};
pub use clipboard::{ClipboardSwapGuard, read_clipboard_text, write_clipboard_text};
pub use cpu::{
    CpuTopology, HighResTimer, MmcssAudioGuard, OrtThreadConfig, cpu_brand_string, cpu_topology,
    detect_cpu_isa_features, ort_affinity_id, ort_llc_thread_config, ort_p_core_thread_config,
    physical_memory_bytes, pin_current_thread_to_p_cores, pin_current_thread_to_primary_p_core,
    pin_current_thread_to_single_cpu_set, sleep_precise,
};
pub use cursor::{
    AgentCursorHandle, hide_agent_cursor, last_agent_cursor_pos, move_agent_cursor,
    pulse_agent_cursor, shutdown_agent_cursor,
};
pub use dpapi::{protect_bytes, unprotect_bytes};
pub use dpi::{
    MonitorDisplayInfo, enable_per_monitor_v2_dpi, enumerate_monitors, virtual_screen_bounds,
    window_dpi,
};
pub use drives::fixed_non_system_drive_roots;
pub use dwm::{
    WindowBackdrop, WindowChromeOptions, apply_window_chrome, is_windows_11_or_newer,
    show_error_dialog, system_prefers_reduced_motion, system_uses_dark_mode,
};
pub use image::encode_frame_jpeg_bytes;
pub use metrics::{ProcessResourceSnapshot, current_process_resources};
pub use mmap::MappedFile;
pub use net::is_tcp_port_listening_local;
pub use notch::{
    NotchAction, NotchButton, NotchHandle, NotchHit, NotchLayout, NotchSnapshot, NotchStatus,
    apply_resize_drag, clamp_notch_window_pos, compute_notch_layout, default_notch_window_rect,
    hit_test_notch,
};
pub use ocr::{
    OcrLineResult, recognize_frame_region_shared, recognize_frame_text, recognize_frame_text_shared,
};
pub use overlay::{
    HighlightShape, OverlayAction, OverlayActions, OverlayArrow, OverlayCue, OverlayHandle,
    OverlayIntent, OverlayRenderReport, OverlaySceneCommand, OverlayTarget, TypewriterReveal,
    choose_highlight_shape, compute_arrow_endpoints, compute_bottom_right_callout_rect,
    compute_centered_callout_rect, compute_compact_callout_rect, poll_left_click_inside_rect,
};
pub use uia::{UiaClient, bump_uia_cache_epoch};
pub use window::{
    DesktopIconInfo, WinEventKind, WinEventWatcher, WindowArrangeMode, active_window,
    active_window_id, arrange_window, close_window, cursor_position, enumerate_desktop_icons,
    enumerate_windows, find_taskbar_window, flush_dwm_frame, focus_window, inspect_window,
    move_resize_window, primary_monitor_rect, validate_window, wait_for_window_event,
    window_bounds_state, window_capture_affinity_excluded, window_capture_origin,
};
