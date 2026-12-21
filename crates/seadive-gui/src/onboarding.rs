use eframe::egui::{
    self, Align, Align2, CornerRadius, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, vec2,
};
use seadive_core::is_loopback_provider_url;
use seadive_intelligence::{ListedModel, find_provider_preset};
use seadive_safety::ApprovalMode;
use seadive_session::{
    ProviderSummary, ProviderTarget, VisionStatusReport, VoiceStatusReport,
    approval_mode_description,
};

use crate::components::{
    BtnVariant, badge, button, hairline, recessed_well, segmented_control, surface_card,
};
use crate::icons::{Icon, paint_icon};
use crate::prefs::ThemeMode;
use crate::theme::{
    font_body, font_mono, font_semibold, text_body, text_caption, text_mono, text_secondary,
};
use crate::tokens::{ColorPalette, RADIUS_MD, RADIUS_SM, RADIUS_XL, SPACE_2, SPACE_3, with_alpha};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingStep {
    Welcome,
    Provider,
    Ready,
}

pub struct OnboardingState {
    pub step: OnboardingStep,
    pub use_custom: bool,
    pub selected_preset_id: String,
    pub custom_name: String,
    pub custom_base_url: String,
    pub api_key: String,
    pub model_id: String,
    pub fetched_models: Vec<ListedModel>,
    pub models_loading: bool,
    pub models_error: Option<String>,
    pub error: Option<String>,
}

impl OnboardingState {
    #[must_use]
    pub fn new(active_preset_or_id: &str, active_model: &str) -> Self {
        let preset_id = if find_provider_preset(active_preset_or_id).is_some() {
            active_preset_or_id.to_string()
        } else {
            "openai".to_string()
        };
        let default_model = if !active_model.trim().is_empty() {
            active_model.to_string()
        } else {
            find_provider_preset(&preset_id)
                .map(|p| p.default_model.to_string())
                .unwrap_or_default()
        };
        Self {
            step: OnboardingStep::Welcome,
            use_custom: false,
            selected_preset_id: preset_id,
            custom_name: String::new(),
            custom_base_url: String::new(),
            api_key: String::new(),
            model_id: default_model,
            fetched_models: Vec::new(),
            models_loading: false,
            models_error: None,
            error: None,
        }
    }

    pub fn select_preset(&mut self, id: &str) {
        self.use_custom = false;
        self.selected_preset_id = id.to_string();
        self.api_key.clear();
        self.fetched_models.clear();
        self.models_loading = false;
        self.models_error = None;
        self.error = None;
        if let Some(preset) = find_provider_preset(id) {
            self.model_id = preset.default_model.to_string();
        }
    }

    #[must_use]
    pub fn selected_target(&self, summaries: &[ProviderSummary]) -> Option<ProviderTarget> {
        if self.use_custom {
            let url = self.custom_base_url.trim();
            if url.is_empty() {
                return None;
            }
            let name = if self.custom_name.trim().is_empty() {
                "Custom".to_string()
            } else {
                self.custom_name.trim().to_string()
            };
            return Some(ProviderTarget {
                id: name.clone(),
                name,
                base_url: url.trim_end_matches('/').to_string(),
                credential_target: String::new(),
                auth_optional: is_loopback_provider_url(url),
            });
        }
        summaries
            .iter()
            .find(|s| s.kind == "builtin" && s.id.eq_ignore_ascii_case(&self.selected_preset_id))
            .map(|s| ProviderTarget {
                id: s.id.clone(),
                name: s.name.clone(),
                base_url: s.base_url.clone(),
                credential_target: s.credential_target.clone(),
                auth_optional: s.auth_optional,
            })
    }
}

pub enum OnboardingAction {
    Skip,
    SetTheme(ThemeMode),
    SetApprovalMode(ApprovalMode),
    FetchModels,
    SaveProviderAndContinue,
    PrepareStt,
    DownloadIconDetect,
    Finish,
}

#[allow(clippy::too_many_arguments)]
pub fn render_onboarding_modal(
    ctx: &egui::Context,
    p: &ColorPalette,
    state: &mut OnboardingState,
    summaries: &[ProviderSummary],
    theme_mode: ThemeMode,
    approval_mode: ApprovalMode,
    active_provider_label: &str,
    active_model: &str,
    credential_present: bool,
    auth_optional: bool,
    voice: &VoiceStatusReport,
    vision: &VisionStatusReport,
    stt_downloading: bool,
    icon_downloading: bool,
) -> Vec<OnboardingAction> {
    let mut actions = Vec::new();
    let screen = ctx.content_rect();

    // Backdrop scrim blocking clicks behind the first-run setup dialog.
    egui::Area::new(egui::Id::unique("onboarding_scrim"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.painter().rect_filled(rect, 0.0, p.bg_scrim);
        });

    let modal_w = (screen.width() - 56.0).clamp(380.0, 620.0);
    let max_body_h = (screen.height() - 210.0).clamp(220.0, 440.0);

    egui::Area::new(egui::Id::unique("onboarding_modal_card"))
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.bg_modal)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(CornerRadius::same(RADIUS_XL))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 14],
                    blur: 36,
                    spread: 0,
                    color: p.shadow_ambient,
                })
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(modal_w);

                    // Header + step indicator.
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                        ui.painter().rect_filled(ir, 7.0, p.accent_subtle);
                        ui.painter().rect_stroke(
                            ir,
                            7.0,
                            Stroke::new(1.0, with_alpha(p.accent, 110)),
                            egui::StrokeKind::Inside,
                        );
                        paint_icon(ui.painter(), ir.shrink(6.0), Icon::Sparkle, p.accent, 1.8);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(
                                RichText::new("Welcome to Seadive")
                                    .font(font_semibold(16.0))
                                    .color(p.text_primary),
                            );
                            let step_label = match state.step {
                                OnboardingStep::Welcome => "Step 1 of 3 — Privacy, Theme & Safety",
                                OnboardingStep::Provider => "Step 2 of 3 — Connect an AI Provider",
                                OnboardingStep::Ready => "Step 3 of 3 — Voice, Vision & Ready",
                            };
                            ui.label(text_caption(step_label, p.text_muted));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if button(ui, p, "Skip", None, BtnVariant::Ghost, 24.0).clicked() {
                                actions.push(OnboardingAction::Skip);
                            }
                        });
                    });

                    ui.add_space(SPACE_2);
                    // Minimal 3-segment progress bar.
                    ui.horizontal(|ui| {
                        let seg_w = (modal_w - 12.0) / 3.0;
                        let active_idx = match state.step {
                            OnboardingStep::Welcome => 0,
                            OnboardingStep::Provider => 1,
                            OnboardingStep::Ready => 2,
                        };
                        for i in 0..3 {
                            let (r, _) = ui.allocate_exact_size(vec2(seg_w, 3.0), Sense::hover());
                            let col = if i <= active_idx {
                                p.accent
                            } else {
                                p.border_subtle
                            };
                            ui.painter().rect_filled(r, 1.5, col);
                        }
                    });

                    ui.add_space(SPACE_3);
                    hairline(ui, p);
                    ui.add_space(SPACE_3);

                    ScrollArea::vertical()
                        .id_salt("onboarding_step_scroll")
                        .max_height(max_body_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| match state.step {
                            OnboardingStep::Welcome => {
                                render_welcome(ui, p, theme_mode, approval_mode, &mut actions);
                            }
                            OnboardingStep::Provider => {
                                render_provider(ui, p, state, summaries, &mut actions);
                            }
                            OnboardingStep::Ready => {
                                render_ready(
                                    ui,
                                    p,
                                    active_provider_label,
                                    active_model,
                                    credential_present,
                                    auth_optional,
                                    approval_mode,
                                    voice,
                                    vision,
                                    stt_downloading,
                                    icon_downloading,
                                    &mut actions,
                                );
                            }
                        });

                    if let Some(err) = &state.error {
                        ui.add_space(SPACE_2);
                        ui.add(egui::Label::new(text_secondary(err, p.error)).wrap());
                    }

                    ui.add_space(SPACE_3);
                    hairline(ui, p);
                    ui.add_space(SPACE_3);

                    // Footer navigation controls.
                    ui.horizontal(|ui| match state.step {
                        OnboardingStep::Welcome => {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button(
                                    ui,
                                    p,
                                    "Next: Connect Provider",
                                    Some(Icon::ChevronRight),
                                    BtnVariant::Primary,
                                    30.0,
                                )
                                .clicked()
                                {
                                    state.error = None;
                                    state.step = OnboardingStep::Provider;
                                }
                            });
                        }
                        OnboardingStep::Provider => {
                            if button(ui, p, "Back", None, BtnVariant::Ghost, 30.0).clicked() {
                                state.error = None;
                                state.step = OnboardingStep::Welcome;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if button(
                                    ui,
                                    p,
                                    "Save & Continue",
                                    Some(Icon::Check),
                                    BtnVariant::Primary,
                                    30.0,
                                )
                                .clicked()
                                {
                                    actions.push(OnboardingAction::SaveProviderAndContinue);
                                }
                                if button(
                                    ui,
                                    p,
                                    "Configure Later",
                                    None,
                                    BtnVariant::Secondary,
                                    30.0,
                                )
                                .clicked()
                                {
                                    state.error = None;
                                    state.step = OnboardingStep::Ready;
                                }
                            });
                        }
                        OnboardingStep::Ready => {
                            if button(ui, p, "Back", None, BtnVariant::Ghost, 30.0).clicked() {
                                state.error = None;
                                state.step = OnboardingStep::Provider;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if button(
                                    ui,
                                    p,
                                    "Start Using Seadive",
                                    Some(Icon::Check),
                                    BtnVariant::Primary,
                                    30.0,
                                )
                                .clicked()
                                {
                                    actions.push(OnboardingAction::Finish);
                                }
                            });
                        }
                    });
                });
        });

    actions
}

fn render_welcome(
    ui: &mut Ui,
    p: &ColorPalette,
    theme_mode: ThemeMode,
    approval_mode: ApprovalMode,
    actions: &mut Vec<OnboardingAction>,
) {
    ui.add(
        egui::Label::new(text_body(
            "Seadive is a local-first Windows desktop automation agent. No API keys, credentials, or user data are bundled with this app.",
            p.text_primary,
        ))
        .wrap(),
    );
    ui.add_space(SPACE_3);

    surface_card(ui, p, Margin::same(12), |ui| {
        bullet_row(
            ui,
            p,
            Icon::Key,
            p.success,
            "Your keys stay on your PC — encrypted locally with Windows DPAPI (keys.dpapi), shared by GUI and CLI, never written to config.toml.",
        );
        ui.add_space(6.0);
        bullet_row(
            ui,
            p,
            Icon::ShieldCheck,
            p.accent,
            "Confirm mode is enabled by default so you approve modifying or consequential actions before they run.",
        );
        ui.add_space(6.0);
        bullet_row(
            ui,
            p,
            Icon::Cpu,
            p.info,
            "Works with OpenAI, Gemini, Anthropic, OpenRouter, Groq, DeepSeek, local Ollama/LM Studio, or any OpenAI-compatible URL.",
        );
    });

    ui.add_space(SPACE_3);
    ui.label(
        RichText::new("Theme")
            .font(font_semibold(12.5))
            .color(p.text_secondary),
    );
    ui.add_space(4.0);
    let theme_opts = [
        (ThemeMode::System, "System"),
        (ThemeMode::Light, "Light"),
        (ThemeMode::Dark, "Dark"),
    ];
    if let Some(next) = segmented_control(ui, p, &theme_opts, theme_mode) {
        actions.push(OnboardingAction::SetTheme(next));
    }

    ui.add_space(SPACE_3);
    ui.label(
        RichText::new("Default Safety Mode")
            .font(font_semibold(12.5))
            .color(p.text_secondary),
    );
    ui.add_space(4.0);
    let mode_opts = [
        (ApprovalMode::Confirm, "Confirm"),
        (ApprovalMode::AutoUi, "Auto-UI"),
        (ApprovalMode::Guide, "Guide"),
        (ApprovalMode::FullAuto, "Full-Auto"),
    ];
    if let Some(next) = segmented_control(ui, p, &mode_opts, approval_mode) {
        actions.push(OnboardingAction::SetApprovalMode(next));
    }
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(text_caption(
            approval_mode_description(approval_mode),
            p.text_muted,
        ))
        .wrap(),
    );
}

fn render_provider(
    ui: &mut Ui,
    p: &ColorPalette,
    state: &mut OnboardingState,
    summaries: &[ProviderSummary],
    actions: &mut Vec<OnboardingAction>,
) {
    ui.label(text_secondary(
        "Pick an AI provider or enter a custom OpenAI-compatible endpoint (e.g. Ollama or LM Studio on localhost).",
        p.text_muted,
    ));
    ui.add_space(SPACE_2);

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for s in summaries.iter().filter(|s| s.kind == "builtin") {
            let selected =
                !state.use_custom && state.selected_preset_id.eq_ignore_ascii_case(&s.id);
            let variant = if selected {
                BtnVariant::SubtleAccent
            } else {
                BtnVariant::Secondary
            };
            if button(ui, p, &s.name, None, variant, 26.0).clicked() {
                state.select_preset(&s.id);
            }
        }
        let custom_variant = if state.use_custom {
            BtnVariant::SubtleAccent
        } else {
            BtnVariant::Secondary
        };
        if button(ui, p, "Custom URL", Some(Icon::Plus), custom_variant, 26.0).clicked() {
            state.use_custom = true;
            state.fetched_models.clear();
            state.models_error = None;
            state.error = None;
        }
    });

    ui.add_space(SPACE_3);

    let (base_url_preview, auth_optional, key_already_saved) = if state.use_custom {
        input_row(
            ui,
            p,
            "Name",
            &mut state.custom_name,
            "e.g. LM Studio",
            false,
        );
        ui.add_space(6.0);
        input_row(
            ui,
            p,
            "Base URL",
            &mut state.custom_base_url,
            "http://localhost:1234/v1 or https://api.example.com/v1",
            false,
        );
        ui.add_space(6.0);
        (
            state.custom_base_url.trim().to_string(),
            is_loopback_provider_url(&state.custom_base_url),
            false,
        )
    } else if let Some(s) = summaries
        .iter()
        .find(|s| s.kind == "builtin" && s.id.eq_ignore_ascii_case(&state.selected_preset_id))
    {
        ui.label(text_mono(&s.base_url, p.text_muted));
        ui.add_space(6.0);
        (s.base_url.clone(), s.auth_optional, s.credential_present)
    } else {
        (String::new(), false, false)
    };

    let key_hint = if key_already_saved {
        "Key already saved in keys.dpapi — leave blank to keep"
    } else if auth_optional {
        "Optional for local / loopback endpoint"
    } else {
        "Enter your API key (saved encrypted in keys.dpapi)"
    };
    input_row(ui, p, "API Key", &mut state.api_key, key_hint, true);
    ui.add_space(6.0);

    ui.horizontal(|ui| {
        ui.add_sized(
            [72.0, 20.0],
            egui::Label::new(text_caption("Model ID", p.text_secondary)),
        );
        recessed_well(ui, p, false, RADIUS_SM, Margin::symmetric(10, 5), |ui| {
            ui.add_sized(
                [(ui.available_width() - 122.0).max(120.0), 20.0],
                TextEdit::singleline(&mut state.model_id)
                    .frame(egui::Frame::new())
                    .font(font_mono(12.0))
                    .hint_text("e.g. gpt-4o"),
            );
        });
        ui.add_enabled_ui(
            !state.models_loading && !base_url_preview.is_empty(),
            |ui| {
                if button(
                    ui,
                    p,
                    if state.models_loading {
                        "Loading…"
                    } else {
                        "Fetch /models"
                    },
                    Some(Icon::Refresh),
                    BtnVariant::Secondary,
                    28.0,
                )
                .clicked()
                {
                    actions.push(OnboardingAction::FetchModels);
                }
            },
        );
    });

    if let Some(err) = &state.models_error {
        ui.add_space(6.0);
        ui.add(egui::Label::new(text_caption(err, p.warning)).wrap());
    }

    if !state.fetched_models.is_empty() {
        ui.add_space(SPACE_2);
        ui.label(text_caption(
            format!(
                "{} models found — click to select:",
                state.fetched_models.len()
            ),
            p.text_muted,
        ));
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(p.bg_recessed)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(RADIUS_MD))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("onboarding_models_scroll")
                    .max_height(110.0)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            for m in state.fetched_models.iter().take(40) {
                                let is_sel = state.model_id.trim() == m.id;
                                if button(
                                    ui,
                                    p,
                                    &m.id,
                                    None,
                                    if is_sel {
                                        BtnVariant::SubtleAccent
                                    } else {
                                        BtnVariant::Secondary
                                    },
                                    24.0,
                                )
                                .clicked()
                                {
                                    state.model_id = m.id.clone();
                                }
                            }
                        });
                    });
            });
    }
}

#[allow(clippy::too_many_arguments)]
fn render_ready(
    ui: &mut Ui,
    p: &ColorPalette,
    active_provider_label: &str,
    active_model: &str,
    credential_present: bool,
    auth_optional: bool,
    approval_mode: ApprovalMode,
    voice: &VoiceStatusReport,
    vision: &VisionStatusReport,
    stt_downloading: bool,
    icon_downloading: bool,
    actions: &mut Vec<OnboardingAction>,
) {
    surface_card(ui, p, Margin::same(12), |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Active Configuration")
                    .font(font_semibold(12.8))
                    .color(p.text_primary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if credential_present {
                    badge(ui, p, "Key OK", p.success);
                } else if auth_optional {
                    badge(ui, p, "Local / Optional", p.info);
                } else {
                    badge(ui, p, "No Key Yet", p.warning);
                }
            });
        });
        ui.add_space(4.0);
        ui.label(text_mono(
            format!(
                "{active_provider_label} · {active_model} · Mode: {}",
                approval_mode.label()
            ),
            p.text_secondary,
        ));
    });

    ui.add_space(SPACE_3);
    ui.label(
        RichText::new("Optional Local Components")
            .font(font_semibold(12.5))
            .color(p.text_secondary),
    );
    ui.add_space(6.0);

    surface_card(ui, p, Margin::same(12), |ui| {
        ui.horizontal(|ui| {
            ui.label(text_body(
                "Windows OCR (built-in text grounding)",
                p.text_primary,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                badge(ui, p, "Ready", p.success);
            });
        });
        ui.add_space(SPACE_2);
        hairline(ui, p);
        ui.add_space(SPACE_2);

        ui.horizontal(|ui| {
            ui.label(text_body(
                "Moonshine Medium STT (offline CPU voice)",
                p.text_primary,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if voice.installed {
                    badge(ui, p, "Installed", p.success);
                } else {
                    ui.add_enabled_ui(!stt_downloading, |ui| {
                        if button(
                            ui,
                            p,
                            if stt_downloading {
                                "Downloading…"
                            } else {
                                "Download (~257 MiB)"
                            },
                            Some(Icon::Download),
                            BtnVariant::Secondary,
                            24.0,
                        )
                        .clicked()
                        {
                            actions.push(OnboardingAction::PrepareStt);
                        }
                    });
                }
            });
        });
        ui.add_space(SPACE_2);
        hairline(ui, p);
        ui.add_space(SPACE_2);

        ui.horizontal(|ui| {
            ui.label(text_body(
                "Icon Detection ONNX (Set-of-Marks)",
                p.text_primary,
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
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
                            24.0,
                        )
                        .clicked()
                        {
                            actions.push(OnboardingAction::DownloadIconDetect);
                        }
                    });
                }
            });
        });
    });

    ui.add_space(SPACE_3);
    ui.add(
        egui::Label::new(text_caption(
            "Shortcuts: Enter runs a task · F2 push-to-talk · F6 safety mode · F9 providers · Ctrl+K quick jump. You can reopen this wizard anytime from Settings or Ctrl+K.",
            p.text_muted,
        ))
        .wrap(),
    );
}

fn bullet_row(ui: &mut Ui, p: &ColorPalette, icon: Icon, color: egui::Color32, text: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (ir, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        paint_icon(ui.painter(), ir, icon, color, 1.7);
        ui.add(egui::Label::new(text_secondary(text, p.text_secondary)).wrap());
    });
}

fn input_row(
    ui: &mut Ui,
    p: &ColorPalette,
    label: &str,
    value: &mut String,
    hint: &str,
    password: bool,
) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [72.0, 20.0],
            egui::Label::new(text_caption(label, p.text_secondary)),
        );
        recessed_well(ui, p, false, RADIUS_SM, Margin::symmetric(10, 5), |ui| {
            ui.add_sized(
                [ui.available_width(), 20.0],
                TextEdit::singleline(value)
                    .password(password)
                    .frame(egui::Frame::new())
                    .font(font_body(12.5))
                    .hint_text(hint),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onboarding_preset_and_custom_selection_work() {
        let mut ob = OnboardingState::new("unknown-id", "");
        assert_eq!(ob.selected_preset_id, "openai");
        assert!(!ob.model_id.is_empty());

        ob.select_preset("ollama");
        assert!(!ob.use_custom);
        assert_eq!(ob.selected_preset_id, "ollama");
        assert!(!ob.model_id.is_empty());

        ob.use_custom = true;
        ob.custom_name = "LM Studio".to_string();
        ob.custom_base_url = "http://localhost:1234/v1/".to_string();
        let target = ob.selected_target(&[]);
        assert!(
            target
                .as_ref()
                .is_some_and(|t| t.auth_optional && t.base_url == "http://localhost:1234/v1")
        );
    }
}
