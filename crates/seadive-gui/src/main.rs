#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod components;
mod icons;
mod modals;
mod motion;
mod onboarding;
mod prefs;
mod theme;
mod timeline;
mod tokens;
mod views;

use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Context;
use eframe::egui;
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use seadive_core::{CliOverrides, default_config_path, load_config};
use seadive_intelligence::{
    ModelBytes, configure_model_bytes_loader, configure_ort_hardware_hint_ex,
};
use seadive_session::{
    cleanup_old_update_artifacts, collect_provider_env_keys, resolve_saved_approval_mode,
    sync_current_install_version,
};
use seadive_telemetry::init_logging;
use seadive_windows::{
    MappedFile, WindowBackdrop, WindowChromeOptions, apply_window_chrome,
    enable_per_monitor_v2_dpi, is_windows_11_or_newer, ort_llc_thread_config, show_error_dialog,
    system_prefers_reduced_motion, system_uses_dark_mode,
};

const ICON_PNG: &[u8] = include_bytes!("../../../assets/seadive-icon.png");

static RENDERER_AUTO: AtomicBool = AtomicBool::new(false);
static USING_WGPU: AtomicBool = AtomicBool::new(false);
static ACTIVE_ADAPTER_SUMMARY: Mutex<Option<String>> = Mutex::new(None);
static LAST_DEVICE_LOST: Mutex<Option<String>> = Mutex::new(None);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RendererChoice {
    Auto,
    Wgpu,
    Glow,
}

fn parse_renderer_choice(raw: Option<&str>) -> RendererChoice {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("glow" | "gl" | "opengl") => RendererChoice::Glow,
        Some("wgpu" | "dx12" | "d3d12" | "vulkan") => RendererChoice::Wgpu,
        _ => RendererChoice::Auto,
    }
}

fn should_auto_use_glow(prefs: &prefs::GuiPrefs, current_version: &str) -> bool {
    prefs.wgpu_fallback_version.as_deref() == Some(current_version)
}

fn is_wgpu_renderer_panic(msg: &str) -> bool {
    msg.contains("egui-wgpu")
        || msg.contains("egui_wgpu")
        || msg.contains("Failed to create staging buffer")
        || msg.contains("wgpu error:")
        || msg.contains("wgpu-core")
}

fn adapter_rank(device_type: wgpu::DeviceType, backend: wgpu::Backend) -> (u8, u8, u8) {
    let hw_tier = match device_type {
        wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::Other => 1,
        wgpu::DeviceType::VirtualGpu => 2,
        wgpu::DeviceType::Cpu => 3,
    };
    let backend_tier = match backend {
        wgpu::Backend::Dx12 => 0,
        wgpu::Backend::Vulkan => 1,
        wgpu::Backend::Gl => 2,
        _ => 3,
    };
    let gpu_tier = match device_type {
        wgpu::DeviceType::IntegratedGpu => 0,
        wgpu::DeviceType::DiscreteGpu => 1,
        _ => 2,
    };
    (hw_tier, backend_tier, gpu_tier)
}

fn select_preferred_adapter(
    adapters: &[wgpu::Adapter],
    compatible_surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
    adapters
        .iter()
        .filter(|adapter| {
            compatible_surface.is_none_or(|surface| adapter.is_surface_supported(surface))
        })
        .min_by_key(|adapter| {
            let info = adapter.get_info();
            adapter_rank(info.device_type, info.backend)
        })
        .cloned()
        .ok_or_else(|| "no compatible wgpu adapter found for window surface".to_string())
}

fn build_wgpu_configuration() -> WgpuConfiguration {
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    if std::env::var_os("WGPU_POWER_PREF").is_none() {
        setup.power_preference = wgpu::PowerPreference::LowPower;
        setup.native_adapter_selector = Some(Arc::new(select_preferred_adapter));
    }
    WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

fn wgpu_renderer_label(backend: wgpu::Backend) -> &'static str {
    match backend {
        wgpu::Backend::Dx12 => "eframe/wgpu (dx12)",
        wgpu::Backend::Vulkan => "eframe/wgpu (vulkan)",
        wgpu::Backend::Gl => "eframe/wgpu (gl)",
        _ => "eframe/wgpu",
    }
}

fn format_adapter_summary(info: &wgpu::AdapterInfo) -> String {
    format!(
        "backend={:?}, type={:?}, name={}, driver={} ({})",
        info.backend, info.device_type, info.name, info.driver, info.driver_info
    )
}

fn record_wgpu_fallback_for_current_version() -> Result<(), String> {
    let mut prefs = prefs::load_gui_prefs();
    let current = env!("CARGO_PKG_VERSION").to_string();
    if prefs.wgpu_fallback_version.as_deref() == Some(current.as_str()) {
        return Ok(());
    }
    prefs.wgpu_fallback_version = Some(current);
    prefs::save_gui_prefs(&prefs)
}

fn crash_log_path() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return PathBuf::from(local).join("Seadive").join("gui-crash.log");
    }
    std::env::temp_dir().join("seadive-gui-crash.log")
}

fn append_crash_log(line: &str) {
    let path = crash_log_path();
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let is_main = thread.name() == Some("main");
        let msg = format!(
            "Seadive GUI panic on thread `{}`: {info}",
            thread.name().unwrap_or("unnamed")
        );
        let adapter = ACTIVE_ADAPTER_SUMMARY
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let lost = LAST_DEVICE_LOST
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut log_entry = msg.clone();
        if let Some(adapter) = &adapter {
            log_entry.push_str(&format!("\n  wgpu adapter: {adapter}"));
        }
        if let Some(lost) = &lost {
            log_entry.push_str(&format!("\n  last device_lost: {lost}"));
        }
        let switched_to_glow = is_main
            && USING_WGPU.load(Ordering::SeqCst)
            && RENDERER_AUTO.load(Ordering::SeqCst)
            && is_wgpu_renderer_panic(&msg)
            && match record_wgpu_fallback_for_current_version() {
                Ok(()) => {
                    log_entry.push_str(
                        "\n  auto-recovery: switched future launches to OpenGL (glow) for this version.",
                    );
                    true
                }
                Err(err) => {
                    log_entry.push_str(&format!("\n  auto-recovery save failed: {err}"));
                    false
                }
            };
        append_crash_log(&log_entry);
        // Only show a blocking MessageBox on the main thread so worker panics never freeze the UI.
        if is_main {
            let tip = if switched_to_glow {
                "Seadive switched future launches to OpenGL (glow) compatibility mode automatically. Please reopen Seadive."
            } else if USING_WGPU.load(Ordering::SeqCst) {
                "Tip: try launching with SEADIVE_GUI_RENDERER=glow if this is a graphics driver issue."
            } else {
                "Tip: check your graphics drivers and the crash log for details."
            };
            show_error_dialog(
                "Seadive encountered an error",
                &format!(
                    "{msg}\n\nDetails were logged to:\n{}\n\n{tip}",
                    crash_log_path().display()
                ),
            );
        }
        default_hook(info);
    }));
}

fn load_app_icon() -> Option<egui::IconData> {
    let decoder = png::Decoder::new(Cursor::new(ICON_PNG));
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Some(egui::IconData {
        rgba: buf,
        width: info.width,
        height: info.height,
    })
}

fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> isize {
    let Ok(handle) = cc.window_handle() else {
        return 0;
    };
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => win32.hwnd.get(),
        _ => 0,
    }
}

struct LaunchContext {
    prefs: prefs::GuiPrefs,
    system_dark: bool,
    system_reduced: bool,
    initial_dark: bool,
    app_icon: Option<egui::IconData>,
    config: seadive_core::AppConfig,
    source: seadive_core::ConfigSource,
    config_path: Option<PathBuf>,
    env_keys: std::collections::HashMap<String, String>,
    model_dir_override: Option<String>,
    force_onboarding: bool,
}

fn run_with_renderer(
    renderer: eframe::Renderer,
    launch: LaunchContext,
) -> Result<(), eframe::Error> {
    USING_WGPU.store(matches!(renderer, eframe::Renderer::Wgpu), Ordering::SeqCst);
    *ACTIVE_ADAPTER_SUMMARY
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    *LAST_DEVICE_LOST.lock().unwrap_or_else(|e| e.into_inner()) = None;

    let mica_enabled = launch.prefs.use_mica && is_windows_11_or_newer();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Seadive")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([860.0, 540.0])
        .with_transparent(mica_enabled);
    if let Some(icon) = launch.app_icon.clone() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer,
        wgpu_options: build_wgpu_configuration(),
        ..Default::default()
    };

    eframe::run_native(
        "Seadive",
        options,
        Box::new(move |cc| {
            let renderer_label = match (&cc.wgpu_render_state, renderer) {
                (Some(rs), eframe::Renderer::Wgpu) => {
                    let info = rs.adapter.get_info();
                    let summary = format_adapter_summary(&info);
                    tracing::info!(adapter = %summary, "selected wgpu adapter");
                    *ACTIVE_ADAPTER_SUMMARY
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) = Some(summary.clone());
                    rs.device.set_device_lost_callback(move |reason, message| {
                        if reason == wgpu::DeviceLostReason::Destroyed {
                            return;
                        }
                        let detail = format!("{reason:?}: {message} [adapter: {summary}]");
                        *LAST_DEVICE_LOST.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(detail.clone());
                        append_crash_log(&format!("wgpu device lost: {detail}"));
                    });
                    wgpu_renderer_label(info.backend)
                }
                (_, eframe::Renderer::Wgpu) => "eframe/wgpu",
                (_, eframe::Renderer::Glow) => "eframe/glow",
            };

            theme::configure_fonts(&cc.egui_ctx);
            let initial_palette = if launch.initial_dark {
                tokens::ColorPalette::DARK
            } else {
                tokens::ColorPalette::LIGHT
            };
            theme::apply_palette(&cc.egui_ctx, &initial_palette);

            let hwnd = extract_win32_hwnd(cc);
            let backdrop = if mica_enabled {
                WindowBackdrop::Mica
            } else {
                WindowBackdrop::None
            };
            let _ = apply_window_chrome(
                hwnd,
                &WindowChromeOptions {
                    dark: launch.initial_dark,
                    caption_rgb: Some(initial_palette.caption_rgb()),
                    border_rgb: Some(initial_palette.border_rgb()),
                    text_rgb: Some(initial_palette.text_rgb()),
                    backdrop,
                    round_corners: true,
                    extend_frame: mica_enabled,
                },
            );

            let initial_approval_mode = resolve_saved_approval_mode(&launch.config);
            let app = app::SeadiveGuiApp::new(
                &cc.egui_ctx,
                launch.app_icon.as_ref(),
                hwnd,
                launch.prefs,
                launch.system_dark,
                launch.system_reduced,
                launch.config,
                launch.source,
                launch.config_path,
                launch.env_keys,
                launch.model_dir_override,
                9222,
                0,
                initial_approval_mode,
                renderer_label,
                launch.force_onboarding,
            )?;
            Ok(Box::new(app))
        }),
    )
}

fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        let _ = writeln!(
            std::io::stdout(),
            "seadive-gui {}",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    let force_onboarding = args.iter().any(|a| a == "--setup");
    let mut cli_renderer: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--renderer" {
            cli_renderer = args.get(i + 1).cloned();
            i += 2;
            continue;
        }
        if let Some(val) = args[i].strip_prefix("--renderer=") {
            cli_renderer = Some(val.to_string());
        }
        i += 1;
    }

    enable_per_monitor_v2_dpi();
    cleanup_old_update_artifacts();
    sync_current_install_version();

    let config_path = default_config_path();
    let env_lookup = |key: &str| std::env::var(key).ok();
    let loaded = load_config(
        config_path.as_deref(),
        false,
        env_lookup,
        &CliOverrides::default(),
    )
    .context("failed to load Seadive configuration")?;
    let _ = init_logging(&loaded.config.logging);

    let llc_cfg = ort_llc_thread_config();
    configure_ort_hardware_hint_ex(
        llc_cfg.encoder_threads,
        llc_cfg.decoder_threads,
        llc_cfg.encoder_affinities,
        llc_cfg.decoder_affinities,
    );
    configure_model_bytes_loader(std::sync::Arc::new(|path| {
        MappedFile::open(path)
            .ok()
            .map(|m| std::sync::Arc::new(m) as ModelBytes)
    }));

    let env_keys = collect_provider_env_keys(&env_lookup);
    let model_dir_override = env_lookup("SEADIVE_MOONSHINE_MODEL_DIR");
    let prefs = prefs::load_gui_prefs();
    let system_dark = system_uses_dark_mode();
    let system_reduced = system_prefers_reduced_motion();
    let initial_dark = prefs.theme_mode.resolves_dark(system_dark);
    let app_icon = load_app_icon();

    let env_renderer = env_lookup("SEADIVE_GUI_RENDERER");
    let choice = parse_renderer_choice(cli_renderer.as_deref().or(env_renderer.as_deref()));
    RENDERER_AUTO.store(choice == RendererChoice::Auto, Ordering::SeqCst);

    let make_launch = || LaunchContext {
        prefs: prefs.clone(),
        system_dark,
        system_reduced,
        initial_dark,
        app_icon: app_icon.clone(),
        config: loaded.config.clone(),
        source: loaded.source.clone(),
        config_path: config_path.clone(),
        env_keys: env_keys.clone(),
        model_dir_override: model_dir_override.clone(),
        force_onboarding,
    };

    // Prefer DirectX 12 on Windows (with integrated GPU first, then Vulkan/GL/WARP fallback)
    // because egui-wgpu defaults to Vulkan first + HighPerformance, which can lose the device
    // on hybrid laptops. If wgpu panics mid-session, future Auto launches switch to glow.
    match choice {
        RendererChoice::Wgpu => run_with_renderer(eframe::Renderer::Wgpu, make_launch())
            .map_err(|err| anyhow::anyhow!("failed running Seadive GUI (wgpu): {err}")),
        RendererChoice::Glow => run_with_renderer(eframe::Renderer::Glow, make_launch())
            .map_err(|err| anyhow::anyhow!("failed running Seadive GUI (glow): {err}")),
        RendererChoice::Auto if should_auto_use_glow(&prefs, env!("CARGO_PKG_VERSION")) => {
            tracing::info!("using glow renderer after previous wgpu crash in this version");
            run_with_renderer(eframe::Renderer::Glow, make_launch())
                .map_err(|err| anyhow::anyhow!("failed running Seadive GUI (glow fallback): {err}"))
        }
        RendererChoice::Auto => match run_with_renderer(eframe::Renderer::Wgpu, make_launch()) {
            Ok(()) => Ok(()),
            Err(wgpu_err) => {
                append_crash_log(&format!(
                    "wgpu renderer initialization failed, falling back to glow: {wgpu_err}"
                ));
                run_with_renderer(eframe::Renderer::Glow, make_launch()).map_err(|glow_err| {
                    anyhow::anyhow!(
                        "failed running Seadive GUI (wgpu: {wgpu_err}; glow fallback: {glow_err})"
                    )
                })
            }
        },
    }
}

fn main() {
    install_panic_hook();
    if let Err(err) = run() {
        let msg = format!("{err:#}");
        append_crash_log(&format!("Seadive GUI startup error: {msg}"));
        show_error_dialog(
            "Seadive failed to start",
            &format!(
                "{msg}\n\nDetails were logged to:\n{}\n\nTip: you can force a renderer with SEADIVE_GUI_RENDERER=wgpu or SEADIVE_GUI_RENDERER=glow.",
                crash_log_path().display()
            ),
        );
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer_choice_parses_aliases_and_defaults_to_auto() {
        assert_eq!(parse_renderer_choice(None), RendererChoice::Auto);
        assert_eq!(parse_renderer_choice(Some("")), RendererChoice::Auto);
        assert_eq!(parse_renderer_choice(Some("auto")), RendererChoice::Auto);
        assert_eq!(parse_renderer_choice(Some("wgpu")), RendererChoice::Wgpu);
        assert_eq!(parse_renderer_choice(Some("DX12")), RendererChoice::Wgpu);
        assert_eq!(parse_renderer_choice(Some("glow")), RendererChoice::Glow);
        assert_eq!(parse_renderer_choice(Some("OpenGL")), RendererChoice::Glow);
    }

    #[test]
    fn adapter_rank_prefers_dx12_integrated_over_vulkan_discrete_and_cpu() {
        let dx12_igpu = adapter_rank(wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Dx12);
        let dx12_dgpu = adapter_rank(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Dx12);
        let vk_igpu = adapter_rank(wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Vulkan);
        let vk_dgpu = adapter_rank(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
        let gl_other = adapter_rank(wgpu::DeviceType::Other, wgpu::Backend::Gl);
        let warp_cpu = adapter_rank(wgpu::DeviceType::Cpu, wgpu::Backend::Dx12);

        assert!(dx12_igpu < dx12_dgpu);
        assert!(dx12_dgpu < vk_igpu);
        assert!(vk_igpu < vk_dgpu);
        assert!(vk_dgpu < gl_other);
        assert!(gl_other < warp_cpu);
    }

    #[test]
    fn detects_wgpu_staging_buffer_panics_and_version_scoped_fallback() {
        let sample = "Seadive GUI panic on thread `main`: panicked at ~\\.cargo\\registry\\src\\index.crates.io-1949cf8c6b5b557f\\egui-wgpu-0.38.1\\src\\renderer.rs:1095:17: Failed to create staging buffer for index data. Index count: 40362.";
        assert!(is_wgpu_renderer_panic(sample));
        assert!(is_wgpu_renderer_panic("wgpu error: Out of Memory"));
        assert!(!is_wgpu_renderer_panic("index out of bounds in session"));

        let mut prefs = prefs::GuiPrefs::default();
        assert!(!should_auto_use_glow(&prefs, "0.1.2"));
        prefs.wgpu_fallback_version = Some("0.1.1".to_string());
        assert!(!should_auto_use_glow(&prefs, "0.1.2"));
        prefs.wgpu_fallback_version = Some("0.1.2".to_string());
        assert!(should_auto_use_glow(&prefs, "0.1.2"));
    }
}
