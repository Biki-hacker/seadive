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

use anyhow::Context;
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use seadive_core::{CliOverrides, default_config_path, load_config};
use seadive_intelligence::configure_ort_hardware_hint;
use seadive_session::{
    cleanup_old_update_artifacts, collect_provider_env_keys, resolve_saved_approval_mode,
};
use seadive_telemetry::init_logging;
use seadive_windows::{
    WindowBackdrop, WindowChromeOptions, apply_window_chrome, enable_per_monitor_v2_dpi,
    is_windows_11_or_newer, ort_p_core_thread_config, show_error_dialog,
    system_prefers_reduced_motion, system_uses_dark_mode,
};

const ICON_PNG: &[u8] = include_bytes!("../../../assets/seadive-icon.png");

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
        append_crash_log(&msg);
        // Only show a blocking MessageBox on the main thread so worker panics never freeze the UI.
        if is_main {
            show_error_dialog(
                "Seadive encountered an error",
                &format!(
                    "{msg}\n\nDetails were logged to:\n{}\n\nTip: try launching with SEADIVE_GUI_RENDERER=glow if this is a graphics driver issue.",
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
    let renderer_label = match renderer {
        eframe::Renderer::Wgpu => "eframe/wgpu",
        eframe::Renderer::Glow => "eframe/glow",
    };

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
        ..Default::default()
    };

    eframe::run_native(
        "Seadive",
        options,
        Box::new(move |cc| {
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

    let (p_core_threads, p_core_affinities) = ort_p_core_thread_config();
    configure_ort_hardware_hint(p_core_threads, p_core_affinities);

    let env_keys = collect_provider_env_keys(&env_lookup);
    let model_dir_override = env_lookup("SEADIVE_MOONSHINE_MODEL_DIR");
    let prefs = prefs::load_gui_prefs();
    let system_dark = system_uses_dark_mode();
    let system_reduced = system_prefers_reduced_motion();
    let initial_dark = prefs.theme_mode.resolves_dark(system_dark);
    let app_icon = load_app_icon();

    let env_renderer = env_lookup("SEADIVE_GUI_RENDERER");
    let choice = parse_renderer_choice(cli_renderer.as_deref().or(env_renderer.as_deref()));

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

    // Prefer wgpu (native DirectX 12 on Windows with Vulkan/GL/WARP fallback) to avoid
    // legacy OpenGL/WGL blank screens and flicker across diverse GPU drivers.
    match choice {
        RendererChoice::Wgpu => run_with_renderer(eframe::Renderer::Wgpu, make_launch())
            .map_err(|err| anyhow::anyhow!("failed running Seadive GUI (wgpu): {err}")),
        RendererChoice::Glow => run_with_renderer(eframe::Renderer::Glow, make_launch())
            .map_err(|err| anyhow::anyhow!("failed running Seadive GUI (glow): {err}")),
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
}
