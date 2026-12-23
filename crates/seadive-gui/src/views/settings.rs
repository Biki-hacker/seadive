use eframe::egui::{self, Align, Layout, Margin, RichText, ScrollArea, Ui, vec2};
use seadive_core::{LogLevel, ThinkingMode};
use seadive_intelligence::supported_thinking_modes;
use seadive_safety::ApprovalMode;
use seadive_session::{
    BenchmarkReport, DoctorReport, ReleaseCheckResult, VisionStatusReport, VoiceStatusReport,
    approval_mode_description,
};

use crate::components::{
    BtnVariant, badge, button, centered_column, hairline, segmented_control, settings_row,
    surface_card,
};
use crate::icons::Icon;
use crate::prefs::{GuiPrefs, MotionMode, ThemeMode};
use crate::theme::{font_semibold, text_caption, text_mono, text_secondary};
use crate::tokens::{ColorPalette, MAX_READING_WIDTH, SPACE_2, SPACE_3, SPACE_4};

pub struct RuntimeConfigDraft {
    pub timeout_ms: u64,
    pub max_retries: usize,
    pub log_level: LogLevel,
    pub dirty: bool,
}

pub enum SettingsAction {
    PrefsChanged,
    SetApprovalMode(ApprovalMode),
    SetThinkingMode(ThinkingMode),
    SetAutoCheckUpdates(bool),
    CheckUpdates,
    InstallUpdate,
    RestartApp,
    ToggleVision,
    ToggleSom(bool),
    SaveRuntimeConfig,
    PrepareStt,
    DownloadIconDetect,
    RunBenchmark,
    RefreshDiagnostics,
    OpenOnboarding,
}

pub struct UpdateUiState<'a> {
    pub auto_check: bool,
    pub checking: bool,
    pub installing: bool,
    pub available: Option<&'a ReleaseCheckResult>,
    pub ready_version: Option<&'a str>,
    pub status_msg: Option<&'a str>,
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    ui: &mut Ui,
    p: &ColorPalette,
    prefs: &mut GuiPrefs,
    system_dark: bool,
    system_reduced: bool,
    approval_mode: ApprovalMode,
    thinking_mode: ThinkingMode,
    vision_enabled: bool,
    som_enabled: bool,
    cdp_port: u16,
    config_draft: &mut RuntimeConfigDraft,
    doctor: &DoctorReport,
    voice: &VoiceStatusReport,
    vision: &VisionStatusReport,
    icon_downloading: bool,
    icon_status_msg: Option<&str>,
    stt_downloading: bool,
    stt_status_msg: Option<&str>,
    benchmark_running: bool,
    benchmark_result: Option<&Result<BenchmarkReport, String>>,
    update: UpdateUiState<'_>,
    memory_label: &str,
    mic_devices: u32,
    renderer_label: &str,
) -> Vec<SettingsAction> {
    let mut actions = Vec::new();

    centered_column(ui, MAX_READING_WIDTH, |ui| {
        ScrollArea::vertical()
                .id_salt("settings_main_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 0,
                            right: 12,
                            top: 0,
                            bottom: 8,
                        })
                        .show(ui, |ui| {
                    // ── Appearance ────────────────────────────────────────────
                    section_heading(ui, p, "Appearance");
                    surface_card(ui, p, Margin::same(16), |ui| {
                        let theme_opts = [
                            (ThemeMode::System, "System"),
                            (ThemeMode::Light, "Light"),
                            (ThemeMode::Dark, "Dark"),
                        ];
                        let theme_note = match prefs.theme_mode {
                            ThemeMode::System if system_dark => {
                                "Follows Windows theme (currently Dark)."
                            }
                            ThemeMode::System => "Follows Windows theme (currently Light).",
                            ThemeMode::Light => "Using Warm Alabaster light theme.",
                            ThemeMode::Dark => "Using Obsidian Slate dark theme.",
                        };
                        settings_row(ui, p, "Theme", theme_note, |ui| {
                            if let Some(next) = segmented_control(ui, p, &theme_opts, prefs.theme_mode)
                            {
                                prefs.theme_mode = next;
                                actions.push(SettingsAction::PrefsChanged);
                            }
                        });
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        let motion_opts = [
                            (MotionMode::System, "System"),
                            (MotionMode::Full, "Full"),
                            (MotionMode::Reduced, "Reduced"),
                        ];
                        let motion_note = match prefs.motion_mode {
                            MotionMode::System if system_reduced => {
                                "Windows currently requests reduced client-area animations."
                            }
                            MotionMode::System => {
                                "Follows Windows settings; settles to zero idle frames."
                            }
                            MotionMode::Full => {
                                "Full smooth transitions; settles to zero idle frames when idle."
                            }
                            MotionMode::Reduced => {
                                "Reduced motion active; skips spatial slides and ambient pulses."
                            }
                        };
                        settings_row(ui, p, "Motion", motion_note, |ui| {
                            if let Some(next) =
                                segmented_control(ui, p, &motion_opts, prefs.motion_mode)
                            {
                                prefs.motion_mode = next;
                                actions.push(SettingsAction::PrefsChanged);
                            }
                        });
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        let mica_opts = [(true, "Mica"), (false, "Solid")];
                        settings_row(
                            ui,
                            p,
                            "Window Material",
                            "Use Windows 11 Mica tint on shell surfaces when supported (takes full effect on restart).",
                            |ui| {
                                if let Some(next) =
                                    segmented_control(ui, p, &mica_opts, prefs.use_mica)
                                {
                                    prefs.use_mica = next;
                                    actions.push(SettingsAction::PrefsChanged);
                                }
                            },
                        );
                    });

                    ui.add_space(SPACE_4);

                    // ── General & Safety ──────────────────────────────────────
                    section_heading(ui, p, "General & Safety");
                    surface_card(ui, p, Margin::same(16), |ui| {
                        let mode_opts = [
                            (ApprovalMode::Confirm, "Confirm"),
                            (ApprovalMode::AutoUi, "Auto-UI"),
                            (ApprovalMode::FullAuto, "Full-Auto"),
                            (ApprovalMode::Guide, "Guide"),
                        ];
                        settings_row(
                            ui,
                            p,
                            "Approval Mode",
                            approval_mode_description(approval_mode),
                            |ui| {
                                if let Some(next) =
                                    segmented_control(ui, p, &mode_opts, approval_mode)
                                {
                                    actions.push(SettingsAction::SetApprovalMode(next));
                                }
                            },
                        );
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        let vis_opts = [(false, "Off"), (true, "On")];
                        settings_row(
                            ui,
                            p,
                            "Vision Capture (F4)",
                            "Attach on-demand Windows Graphics Capture screenshots when accessibility data is insufficient.",
                            |ui| {
                                if let Some(next) =
                                    segmented_control(ui, p, &vis_opts, vision_enabled)
                                    && next != vision_enabled
                                {
                                    actions.push(SettingsAction::ToggleVision);
                                }
                            },
                        );
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        let som_opts = [(false, "Off"), (true, "On")];
                        settings_row(
                            ui,
                            p,
                            "Set-of-Marks Grounding",
                            "Run local OCR & icon detection labels to assist visual targeting.",
                            |ui| {
                                if let Some(next) =
                                    segmented_control(ui, p, &som_opts, som_enabled)
                                    && next != som_enabled
                                {
                                    actions.push(SettingsAction::ToggleSom(next));
                                }
                            },
                        );
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        settings_row(
                            ui,
                            p,
                            "Browser CDP Port",
                            "Loopback-only debugging endpoint configured for this session.",
                            |ui| {
                                badge(ui, p, &format!("127.0.0.1:{cdp_port}"), p.text_muted);
                            },
                        );
                    });

                    ui.add_space(SPACE_4);

                    // ── Intelligence Runtime (`config.toml`) ──────────────────
                    section_heading(ui, p, "Intelligence Runtime");
                    surface_card(ui, p, Margin::same(16), |ui| {
                        let thinking_opts_raw = supported_thinking_modes(
                            &doctor.config.intelligence.base_url,
                            &doctor.config.intelligence.model,
                        );
                        let thinking_opts: Vec<(ThinkingMode, &'static str)> = thinking_opts_raw
                            .iter()
                            .map(|&m| (m, m.label()))
                            .collect();
                        let thinking_note = if thinking_opts.len() <= 1 {
                            "Current provider/model uses standard non-thinking mode."
                        } else {
                            "Provider- and model-specific reasoning depth (persisted to config.toml)."
                        };
                        settings_row(ui, p, "Thinking Mode", thinking_note, |ui| {
                            if thinking_opts.len() <= 1 {
                                badge(ui, p, "Standard", p.text_muted);
                            } else if let Some(next) =
                                segmented_control(ui, p, &thinking_opts, thinking_mode)
                                && next != thinking_mode
                            {
                                actions.push(SettingsAction::SetThinkingMode(next));
                            }
                        });
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        settings_row(
                            ui,
                            p,
                            "Request Timeout",
                            "HTTP timeout per model request in milliseconds (persisted to config.toml).",
                            |ui| {
                                let opts = [
                                    (30_000_u64, "30 s"),
                                    (60_000, "60 s"),
                                    (120_000, "120 s"),
                                    (240_000, "240 s"),
                                ];
                                if let Some(next) =
                                    segmented_control(ui, p, &opts, config_draft.timeout_ms)
                                {
                                    config_draft.timeout_ms = next;
                                    config_draft.dirty = true;
                                }
                            },
                        );
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        settings_row(
                            ui,
                            p,
                            "Max Retries",
                            "Bounded automatic transport retries on transient provider errors.",
                            |ui| {
                                let opts = [(0_usize, "0"), (1, "1"), (2, "2"), (3, "3"), (5, "5")];
                                if let Some(next) =
                                    segmented_control(ui, p, &opts, config_draft.max_retries)
                                {
                                    config_draft.max_retries = next;
                                    config_draft.dirty = true;
                                }
                            },
                        );
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        settings_row(
                            ui,
                            p,
                            "Log Level",
                            "Structured tracing verbosity saved in config.toml.",
                            |ui| {
                                let opts = [
                                    (LogLevel::Error, "error"),
                                    (LogLevel::Warn, "warn"),
                                    (LogLevel::Info, "info"),
                                    (LogLevel::Debug, "debug"),
                                ];
                                if let Some(next) =
                                    segmented_control(ui, p, &opts, config_draft.log_level)
                                {
                                    config_draft.log_level = next;
                                    config_draft.dirty = true;
                                }
                            },
                        );

                        ui.add_space(SPACE_3);
                        ui.horizontal(|ui| {
                            ui.label(text_mono(
                                doctor
                                    .source
                                    .config_file
                                    .as_ref()
                                    .map_or_else(|| "<no config path>".to_string(), |d| d.display().to_string()),
                                p.text_muted,
                            ));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_enabled_ui(config_draft.dirty, |ui| {
                                    if button(
                                        ui,
                                        p,
                                        "Save to config.toml",
                                        Some(Icon::Check),
                                        BtnVariant::Primary,
                                        28.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(SettingsAction::SaveRuntimeConfig);
                                    }
                                });
                            });
                        });
                    });

                    ui.add_space(SPACE_4);

                    // ── Voice & Vision Models ─────────────────────────────────
                    section_heading(ui, p, "Local Models (Voice & Vision)");
                    surface_card(ui, p, Margin::same(16), |ui| {
                        settings_row(
                            ui,
                            p,
                            "Moonshine Medium STT (CPU ONNX)",
                            &format!(
                                "{} enc / {} dec threads · {}",
                                voice.recommended_cpu_threads,
                                voice.recommended_decoder_threads.max(1),
                                voice.model_dir.display()
                            ),
                            |ui| {
                                if voice.turbo_cpu_recommended {
                                    badge(ui, p, "Turbo CPU Mode", p.warning);
                                }
                                if voice.installed {
                                    badge(ui, p, "Installed", p.success);
                                } else {
                                    badge(ui, p, "Missing", p.warning);
                                }
                                ui.add_enabled_ui(!stt_downloading, |ui| {
                                    if button(
                                        ui,
                                        p,
                                        if stt_downloading {
                                            "Downloading…"
                                        } else if voice.installed {
                                            "Preload"
                                        } else {
                                            "Download (~257 MiB)"
                                        },
                                        Some(Icon::Download),
                                        BtnVariant::Secondary,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(SettingsAction::PrepareStt);
                                    }
                                });
                            },
                        );
                        if !voice.missing_files.is_empty() {
                            ui.add_space(4.0);
                            ui.label(text_caption(
                                format!("Missing files: {}", voice.missing_files.join(", ")),
                                p.warning,
                            ));
                        }
                        if let Some(msg) = stt_status_msg {
                            ui.add_space(4.0);
                            ui.label(text_caption(msg, p.error));
                        }
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        settings_row(
                            ui,
                            p,
                            "Windows OCR",
                            "Built-in Windows.Media.Ocr engine (zero download required).",
                            |ui| {
                                badge(ui, p, "Built-in", p.success);
                            },
                        );
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        settings_row(
                            ui,
                            p,
                            "Icon Detection ONNX",
                            &vision.icon_detect_path.display().to_string(),
                            |ui| {
                                if vision.icon_detect_installed {
                                    badge(ui, p, "Installed", p.success);
                                } else {
                                    ui.add_enabled_ui(!icon_downloading, |ui| {
                                        if button(
                                            ui,
                                            p,
                                            if icon_downloading {
                                                "Downloading…"
                                            } else {
                                                "Download (~3 MiB)"
                                            },
                                            Some(Icon::Download),
                                            BtnVariant::Secondary,
                                            26.0,
                                        )
                                        .clicked()
                                        {
                                            actions.push(SettingsAction::DownloadIconDetect);
                                        }
                                    });
                                }
                            },
                        );
                        if let Some(msg) = icon_status_msg {
                            ui.add_space(4.0);
                            ui.label(text_caption(msg, p.text_muted));
                        }
                    });

                    ui.add_space(SPACE_4);

                    // ── Diagnostics & Performance ─────────────────────────────
                    section_heading(ui, p, "Diagnostics & Performance");
                    surface_card(ui, p, Margin::same(16), |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Environment Snapshot")
                                    .font(font_semibold(13.0))
                                    .color(p.text_primary),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if button(
                                    ui,
                                    p,
                                    "Refresh",
                                    Some(Icon::Refresh),
                                    BtnVariant::Ghost,
                                    26.0,
                                )
                                .clicked()
                                {
                                    actions.push(SettingsAction::RefreshDiagnostics);
                                }
                                ui.add_enabled_ui(!benchmark_running, |ui| {
                                    if button(
                                        ui,
                                        p,
                                        if benchmark_running {
                                            "Benchmarking…"
                                        } else {
                                            "Run Benchmark"
                                        },
                                        Some(Icon::Gauge),
                                        BtnVariant::Secondary,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(SettingsAction::RunBenchmark);
                                    }
                                });
                            });
                        });
                        ui.add_space(SPACE_2);
                        kv_row(ui, p, "Platform", &format!("{} / {}", doctor.os, doctor.arch));
                        kv_row(ui, p, "WGC Capture", if doctor.wgc_supported { "Supported" } else { "Unavailable" });
                        kv_row(ui, p, "Active Endpoint", &format!("{} ({})", doctor.config.intelligence.model, doctor.config.intelligence.base_url));
                        kv_row(ui, p, "Process Memory", memory_label);
                        kv_row(ui, p, "Microphones", &format!("{mic_devices} detected"));

                        if let Some(res) = benchmark_result {
                            ui.add_space(SPACE_3);
                            hairline(ui, p);
                            ui.add_space(SPACE_2);
                            match res {
                                Ok(b) => {
                                    kv_row(
                                        ui,
                                        p,
                                        "Idle RAM / CPU",
                                        &format!(
                                            "{:.2} MiB WS · {:.2} MiB Priv · {:.2}% CPU",
                                            b.idle_memory.working_set_mb,
                                            b.idle_memory.private_mb,
                                            b.idle_cpu_percent
                                        ),
                                    );
                                    kv_row(
                                        ui,
                                        p,
                                        "Window Enum",
                                        &format!(
                                            "p50 {:.2} ms · p95 {:.2} ms",
                                            b.window_enumeration.p50_ms, b.window_enumeration.p95_ms
                                        ),
                                    );
                                    kv_row(
                                        ui,
                                        p,
                                        "Local Dispatch",
                                        &format!(
                                            "p50 {:.2} ms · p95 {:.2} ms",
                                            b.local_action_dispatch.p50_ms,
                                            b.local_action_dispatch.p95_ms
                                        ),
                                    );
                                    if let Some(uia) = &b.uia_shallow_tree {
                                        kv_row(
                                            ui,
                                            p,
                                            "UIA Shallow Tree",
                                            &format!("p50 {:.2} ms · p95 {:.2} ms", uia.p50_ms, uia.p95_ms),
                                        );
                                    }
                                }
                                Err(err) => {
                                    ui.label(text_secondary(err, p.error));
                                }
                            }
                        }
                    });

                    ui.add_space(SPACE_4);

                    // ── Updates (GitHub Releases) ─────────────────────────────
                    section_heading(ui, p, "Updates");
                    surface_card(ui, p, Margin::same(16), |ui| {
                        let auto_opts = [(true, "On"), (false, "Off")];
                        settings_row(
                            ui,
                            p,
                            "Check automatically on startup",
                            "Checks GitHub Releases (Biki-hacker/seadive) when Seadive opens.",
                            |ui| {
                                if let Some(next) =
                                    segmented_control(ui, p, &auto_opts, update.auto_check)
                                    && next != update.auto_check
                                {
                                    actions.push(SettingsAction::SetAutoCheckUpdates(next));
                                }
                            },
                        );
                        ui.add_space(SPACE_3);
                        hairline(ui, p);
                        ui.add_space(SPACE_3);

                        settings_row(
                            ui,
                            p,
                            "Manual Check & Install",
                            "Updates seadive-gui.exe (and seadive.exe if installed) with SHA-256 verification.",
                            |ui| {
                                if let Some(ready_ver) = update.ready_version {
                                    badge(ui, p, &format!("v{ready_ver} ready"), p.success);
                                    if button(
                                        ui,
                                        p,
                                        "Restart App",
                                        Some(Icon::Refresh),
                                        BtnVariant::Primary,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(SettingsAction::RestartApp);
                                    }
                                } else {
                                    ui.add_enabled_ui(!update.checking && !update.installing, |ui| {
                                        if button(
                                            ui,
                                            p,
                                            if update.checking {
                                                "Checking…"
                                            } else {
                                                "Check for Updates"
                                            },
                                            Some(Icon::Refresh),
                                            BtnVariant::Secondary,
                                            26.0,
                                        )
                                        .clicked()
                                        {
                                            actions.push(SettingsAction::CheckUpdates);
                                        }
                                        if let Some(rel) = update.available
                                            && rel.update_available
                                            && button(
                                                ui,
                                                p,
                                                if update.installing {
                                                    "Updating…"
                                                } else {
                                                    "Update Now"
                                                },
                                                Some(Icon::Download),
                                                BtnVariant::Primary,
                                                26.0,
                                            )
                                            .clicked()
                                        {
                                            actions.push(SettingsAction::InstallUpdate);
                                        }
                                    });
                                }
                            },
                        );
                        if let Some(msg) = update.status_msg {
                            ui.add_space(4.0);
                            ui.label(text_caption(msg, p.text_secondary));
                        }
                    });

                    ui.add_space(SPACE_4);

                    // ── About & Roadmap (honest active vs planned status) ─────
                    section_heading(ui, p, "About Seadive");
                    surface_card(ui, p, Margin::same(16), |ui| {
                        kv_row(ui, p, "Version", &format!("v{}", doctor.version));
                        kv_row(
                            ui,
                            p,
                            "Runtime",
                            &format!("Rust · {renderer_label} · seadive-session (in-process)"),
                        );
                        kv_row(ui, p, "Design System", "Tactile Swiss v0.2 · Mineral Sea-Teal");
                        ui.add_space(SPACE_2);
                        ui.horizontal(|ui| {
                            if button(
                                ui,
                                p,
                                "Run Setup Wizard",
                                Some(Icon::Sparkle),
                                BtnVariant::Secondary,
                                26.0,
                            )
                            .clicked()
                            {
                                actions.push(SettingsAction::OpenOnboarding);
                            }
                        });
                        ui.add_space(SPACE_2);
                        hairline(ui, p);
                        ui.add_space(SPACE_2);
                        ui.label(text_caption(
                            "Deferred / Planned (SPEC.md §19, not yet implemented): offline local LLM runtime, GPU vision inference, multi-agent orchestration, cloud sync, plugin marketplace, remote control.",
                            p.text_muted,
                        ));
                    });

                    ui.add_space(SPACE_3);
                        });
                });
    });

    actions
}

fn section_heading(ui: &mut Ui, p: &ColorPalette, title: &str) {
    ui.label(
        RichText::new(title)
            .font(font_semibold(13.0))
            .color(p.text_secondary),
    );
    ui.add_space(SPACE_2);
}

fn kv_row(ui: &mut Ui, p: &ColorPalette, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [140.0, 18.0],
            egui::Label::new(text_secondary(key, p.text_muted)),
        );
        ui.add(egui::Label::new(text_mono(value, p.text_primary)).wrap());
    });
    ui.add_space(vec2(0.0, 2.0).y);
}
