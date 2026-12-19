#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod components;
mod icons;
mod modals;
mod motion;
mod prefs;
mod theme;
mod timeline;
mod tokens;
mod views;

use std::io::Cursor;

use anyhow::Context;
use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use seadive_core::{CliOverrides, default_config_path, load_config};
use seadive_intelligence::configure_ort_hardware_hint;
use seadive_safety::ApprovalMode;
use seadive_session::collect_provider_env_keys;
use seadive_telemetry::init_logging;
use seadive_windows::{
    WindowBackdrop, WindowChromeOptions, apply_window_chrome, enable_per_monitor_v2_dpi,
    ort_p_core_thread_config, system_prefers_reduced_motion, system_uses_dark_mode,
};

const ICON_PNG: &[u8] = include_bytes!("../../../assets/seadive-icon.png");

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

fn main() -> anyhow::Result<()> {
    enable_per_monitor_v2_dpi();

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
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Seadive")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([860.0, 540.0])
        .with_transparent(prefs.use_mica);
    if let Some(icon) = app_icon.clone() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    eframe::run_native(
        "Seadive",
        options,
        Box::new(move |cc| {
            theme::configure_fonts(&cc.egui_ctx);
            let initial_palette = if initial_dark {
                tokens::ColorPalette::DARK
            } else {
                tokens::ColorPalette::LIGHT
            };
            theme::apply_palette(&cc.egui_ctx, &initial_palette);

            let hwnd = extract_win32_hwnd(cc);
            let backdrop = if prefs.use_mica {
                WindowBackdrop::Mica
            } else {
                WindowBackdrop::None
            };
            let _ = apply_window_chrome(
                hwnd,
                &WindowChromeOptions {
                    dark: initial_dark,
                    caption_rgb: Some(initial_palette.caption_rgb()),
                    border_rgb: Some(initial_palette.border_rgb()),
                    text_rgb: Some(initial_palette.text_rgb()),
                    backdrop,
                    round_corners: true,
                    extend_frame: prefs.use_mica,
                },
            );

            let app = app::SeadiveGuiApp::new(
                &cc.egui_ctx,
                app_icon.as_ref(),
                hwnd,
                prefs,
                system_dark,
                system_reduced,
                loaded.config,
                loaded.source,
                config_path,
                env_keys,
                model_dir_override,
                9222,
                0,
                ApprovalMode::Confirm,
            )?;
            Ok(Box::new(app))
        }),
    )
    .map_err(|err| anyhow::anyhow!("failed running Seadive GUI: {err}"))?;

    Ok(())
}
