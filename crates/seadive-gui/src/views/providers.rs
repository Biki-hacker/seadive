use eframe::egui::{self, Align, Layout, Margin, RichText, ScrollArea, TextEdit, Ui};
use seadive_intelligence::ListedModel;
use seadive_session::{ProviderSummary, ProviderTarget, filter_listed_models};

use crate::components::{
    BtnVariant, badge, button, centered_column, hairline, recessed_well, surface_card,
    surface_card_accent,
};
use crate::icons::Icon;
use crate::theme::{font_body, font_mono, font_semibold, text_caption, text_mono, text_secondary};
use crate::tokens::{ColorPalette, MAX_READING_WIDTH, RADIUS_SM, SPACE_2, SPACE_3};

pub struct ModelsPanelState {
    pub target: ProviderTarget,
    pub loading: bool,
    pub error: Option<String>,
    pub models: Vec<ListedModel>,
    pub filter: String,
    pub manual_model: String,
}

pub struct ApiKeyDraft {
    pub target: ProviderTarget,
    pub input: String,
    pub open_models_after: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct CustomProviderDraft {
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub error: Option<String>,
}

pub enum ProvidersAction {
    Refresh,
    OpenCustomDraft,
    SaveCustomProvider,
    CancelCustomDraft,
    SaveApiKey,
    CancelApiKey,
    OpenModels(ProviderTarget),
    RefreshModels(ProviderTarget),
    CloseModels,
    ActivateModel(ProviderTarget, String),
    OpenKeyDraft(ProviderTarget, bool),
    DeleteCustom(String),
}

#[allow(clippy::too_many_arguments)]
pub fn render(
    ui: &mut Ui,
    p: &ColorPalette,
    summaries: &[ProviderSummary],
    active_provider_label: &str,
    active_model: &str,
    active_base_url: &str,
    credential_present: bool,
    auth_optional: bool,
    custom_draft: &mut Option<CustomProviderDraft>,
    api_key_draft: &mut Option<ApiKeyDraft>,
    models_panel: &mut Option<ModelsPanelState>,
    confirm_remove: &mut Option<String>,
) -> Vec<ProvidersAction> {
    let mut actions = Vec::new();

    centered_column(ui, MAX_READING_WIDTH, |ui| {
        // Top action bar.
        ui.horizontal(|ui| {
                ui.label(text_secondary(
                    "OpenAI-compatible endpoints, Windows Credential Manager keys, and live /models discovery.",
                    p.text_muted,
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(
                        ui,
                        p,
                        "Add Custom",
                        Some(Icon::Plus),
                        BtnVariant::Primary,
                        28.0,
                    )
                    .clicked()
                    {
                        actions.push(ProvidersAction::OpenCustomDraft);
                    }
                    if button(
                        ui,
                        p,
                        "Refresh",
                        Some(Icon::Refresh),
                        BtnVariant::Secondary,
                        28.0,
                    )
                    .clicked()
                    {
                        actions.push(ProvidersAction::Refresh);
                    }
                });
            });

        ui.add_space(SPACE_3);

        // Active endpoint summary card.
        surface_card_accent(ui, p, p.accent, Margin::same(14), |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        badge(ui, p, "ACTIVE", p.accent);
                        ui.label(
                            RichText::new(active_provider_label)
                                .font(font_semibold(14.5))
                                .color(p.text_primary),
                        );
                        if credential_present {
                            badge(ui, p, "Key OK", p.success);
                        } else if auth_optional {
                            badge(ui, p, "Local / Optional", p.info);
                        } else {
                            badge(ui, p, "No Key", p.error);
                        }
                    });
                    ui.add_space(3.0);
                    ui.label(text_mono(
                        format!("{active_model}  ·  {active_base_url}"),
                        p.text_secondary,
                    ));
                });
            });
        });

        ui.add_space(SPACE_3);

        ScrollArea::vertical()
            .id_salt("providers_main_scroll")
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
                        if let Some(draft) = custom_draft.as_mut() {
                            surface_card(ui, p, Margin::same(16), |ui| {
                                ui.label(
                                    RichText::new("Add Custom OpenAI-Compatible Provider")
                                        .font(font_semibold(13.5))
                                        .color(p.text_primary),
                                );
                                ui.add_space(SPACE_2);
                                labeled_input(
                                    ui,
                                    p,
                                    "Name",
                                    &mut draft.name,
                                    "e.g. LM Studio",
                                    false,
                                );
                                ui.add_space(6.0);
                                labeled_input(
                                    ui,
                                    p,
                                    "Base URL",
                                    &mut draft.base_url,
                                    "http://localhost:1234/v1 or https://api.example.com/v1",
                                    false,
                                );
                                ui.add_space(6.0);
                                labeled_input(
                                    ui,
                                    p,
                                    "API Key",
                                    &mut draft.api_key,
                                    "Optional for localhost (stored in Credential Manager)",
                                    true,
                                );
                                if let Some(err) = &draft.error {
                                    ui.add_space(6.0);
                                    ui.label(text_secondary(err, p.error));
                                }
                                ui.add_space(SPACE_3);
                                ui.horizontal(|ui| {
                                    if button(
                                        ui,
                                        p,
                                        "Save & Browse Models",
                                        Some(Icon::Check),
                                        BtnVariant::Primary,
                                        28.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(ProvidersAction::SaveCustomProvider);
                                    }
                                    if button(ui, p, "Cancel", None, BtnVariant::Ghost, 28.0)
                                        .clicked()
                                    {
                                        actions.push(ProvidersAction::CancelCustomDraft);
                                    }
                                });
                            });
                            ui.add_space(SPACE_3);
                        }

                        if let Some(draft) = api_key_draft.as_mut() {
                            surface_card(ui, p, Margin::same(16), |ui| {
                                ui.label(
                                    RichText::new(format!("Set API Key — {}", draft.target.name))
                                        .font(font_semibold(13.5))
                                        .color(p.text_primary),
                                );
                                ui.label(text_caption(
                                    format!(
                                        "Stored encrypted in Windows Credential Manager ({})",
                                        draft.target.credential_target
                                    ),
                                    p.text_muted,
                                ));
                                ui.add_space(SPACE_2);
                                recessed_well(
                                    ui,
                                    p,
                                    true,
                                    RADIUS_SM,
                                    Margin::symmetric(10, 6),
                                    |ui| {
                                        ui.add_sized(
                                            [ui.available_width(), 22.0],
                                            TextEdit::singleline(&mut draft.input)
                                                .password(true)
                                                .frame(egui::Frame::new())
                                                .font(font_mono(12.0))
                                                .hint_text("sk-…"),
                                        );
                                    },
                                );
                                if let Some(err) = &draft.error {
                                    ui.add_space(6.0);
                                    ui.label(text_secondary(err, p.error));
                                }
                                ui.add_space(SPACE_3);
                                ui.horizontal(|ui| {
                                    if button(
                                        ui,
                                        p,
                                        "Save Key",
                                        Some(Icon::Key),
                                        BtnVariant::Primary,
                                        28.0,
                                    )
                                    .clicked()
                                    {
                                        actions.push(ProvidersAction::SaveApiKey);
                                    }
                                    if button(ui, p, "Cancel", None, BtnVariant::Ghost, 28.0)
                                        .clicked()
                                    {
                                        actions.push(ProvidersAction::CancelApiKey);
                                    }
                                });
                            });
                            ui.add_space(SPACE_3);
                        }

                        if let Some(panel) = models_panel.as_mut() {
                            surface_card_accent(ui, p, p.info, Margin::same(16), |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "Models — {}",
                                                panel.target.name
                                            ))
                                            .font(font_semibold(13.5))
                                            .color(p.text_primary),
                                        );
                                        ui.label(text_mono(&panel.target.base_url, p.text_muted));
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if button(
                                            ui,
                                            p,
                                            "Close",
                                            Some(Icon::Close),
                                            BtnVariant::Ghost,
                                            26.0,
                                        )
                                        .clicked()
                                        {
                                            actions.push(ProvidersAction::CloseModels);
                                        }
                                        if button(
                                            ui,
                                            p,
                                            "Refresh /models",
                                            Some(Icon::Refresh),
                                            BtnVariant::Secondary,
                                            26.0,
                                        )
                                        .clicked()
                                        {
                                            actions.push(ProvidersAction::RefreshModels(
                                                panel.target.clone(),
                                            ));
                                        }
                                    });
                                });
                                ui.add_space(SPACE_2);
                                recessed_well(
                                    ui,
                                    p,
                                    false,
                                    RADIUS_SM,
                                    Margin::symmetric(10, 5),
                                    |ui| {
                                        ui.add_sized(
                                            [ui.available_width(), 20.0],
                                            TextEdit::singleline(&mut panel.filter)
                                                .frame(egui::Frame::new())
                                                .font(font_body(12.5))
                                                .hint_text("Filter compatible models…"),
                                        );
                                    },
                                );
                                if panel.loading {
                                    ui.add_space(6.0);
                                    ui.label(text_secondary(
                                        "Fetching /models from endpoint…",
                                        p.info,
                                    ));
                                }
                                if let Some(err) = &panel.error {
                                    ui.add_space(6.0);
                                    ui.add(egui::Label::new(text_secondary(err, p.error)).wrap());
                                }
                                ui.add_space(SPACE_2);
                                let filtered = filter_listed_models(&panel.models, &panel.filter);
                                ScrollArea::vertical()
                                    .id_salt("models_picker_scroll")
                                    .max_height(190.0)
                                    .show(ui, |ui| {
                                        for m in filtered {
                                            ui.horizontal(|ui| {
                                                if button(
                                                    ui,
                                                    p,
                                                    &m.id,
                                                    Some(Icon::Cpu),
                                                    BtnVariant::Secondary,
                                                    26.0,
                                                )
                                                .clicked()
                                                {
                                                    actions.push(ProvidersAction::ActivateModel(
                                                        panel.target.clone(),
                                                        m.id.clone(),
                                                    ));
                                                }
                                                if m.supports_vision == Some(true) {
                                                    badge(ui, p, "vision", p.accent);
                                                }
                                                if let Some(ctx) = m.context_length {
                                                    ui.label(text_mono(
                                                        format!("{}k ctx", ctx / 1000),
                                                        p.text_muted,
                                                    ));
                                                }
                                            });
                                            ui.add_space(3.0);
                                        }
                                    });
                                ui.add_space(SPACE_2);
                                hairline(ui, p);
                                ui.add_space(SPACE_2);
                                ui.horizontal(|ui| {
                                    ui.label(text_caption("Manual ID", p.text_muted));
                                    recessed_well(
                                        ui,
                                        p,
                                        false,
                                        RADIUS_SM,
                                        Margin::symmetric(8, 4),
                                        |ui| {
                                            ui.add_sized(
                                                [(ui.available_width() - 140.0).max(140.0), 20.0],
                                                TextEdit::singleline(&mut panel.manual_model)
                                                    .frame(egui::Frame::new())
                                                    .font(font_mono(12.0)),
                                            );
                                        },
                                    );
                                    if button(
                                        ui,
                                        p,
                                        "Activate",
                                        None,
                                        BtnVariant::SubtleAccent,
                                        26.0,
                                    )
                                    .clicked()
                                    {
                                        let m = panel.manual_model.trim().to_string();
                                        if !m.is_empty() {
                                            actions.push(ProvidersAction::ActivateModel(
                                                panel.target.clone(),
                                                m,
                                            ));
                                        }
                                    }
                                });
                            });
                            ui.add_space(SPACE_3);
                        }

                        // Provider list inside one clean grouped card with hairlines.
                        surface_card(ui, p, Margin::same(0), |ui| {
                            for (idx, s) in summaries.iter().enumerate() {
                                if idx > 0 {
                                    hairline(ui, p);
                                }
                                let target = ProviderTarget {
                                    id: s.id.clone(),
                                    name: s.name.clone(),
                                    base_url: s.base_url.clone(),
                                    credential_target: s.credential_target.clone(),
                                    auth_optional: s.auth_optional,
                                };
                                egui::Frame::new()
                                    .fill(if s.active {
                                        p.accent_subtle
                                    } else {
                                        egui::Color32::TRANSPARENT
                                    })
                                    .inner_margin(Margin::symmetric(14, 11))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    ui.label(
                                                        RichText::new(&s.name)
                                                            .font(font_semibold(13.0))
                                                            .color(if s.active {
                                                                p.accent
                                                            } else {
                                                                p.text_primary
                                                            }),
                                                    );
                                                    if s.active {
                                                        badge(ui, p, "Active", p.accent);
                                                    }
                                                    if s.kind == "custom" {
                                                        badge(ui, p, "Custom", p.info);
                                                    }
                                                    if s.credential_present {
                                                        badge(ui, p, "Key OK", p.success);
                                                    } else if s.auth_optional {
                                                        badge(ui, p, "Local", p.info);
                                                    } else {
                                                        badge(ui, p, "No Key", p.error);
                                                    }
                                                });
                                                ui.label(text_mono(&s.base_url, p.text_muted));
                                            });
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    if s.kind == "custom" {
                                                        if confirm_remove.as_deref()
                                                            == Some(s.name.as_str())
                                                        {
                                                            if button(
                                                                ui,
                                                                p,
                                                                "Cancel",
                                                                None,
                                                                BtnVariant::Ghost,
                                                                26.0,
                                                            )
                                                            .clicked()
                                                            {
                                                                *confirm_remove = None;
                                                            }
                                                            if button(
                                                                ui,
                                                                p,
                                                                "Confirm",
                                                                Some(Icon::Trash),
                                                                BtnVariant::DangerSolid,
                                                                26.0,
                                                            )
                                                            .clicked()
                                                            {
                                                                actions.push(
                                                                    ProvidersAction::DeleteCustom(
                                                                        s.name.clone(),
                                                                    ),
                                                                );
                                                                *confirm_remove = None;
                                                            }
                                                        } else if button(
                                                            ui,
                                                            p,
                                                            "Remove",
                                                            Some(Icon::Trash),
                                                            BtnVariant::Danger,
                                                            26.0,
                                                        )
                                                        .clicked()
                                                        {
                                                            *confirm_remove = Some(s.name.clone());
                                                        }
                                                    }
                                                    if button(
                                                        ui,
                                                        p,
                                                        "Key",
                                                        Some(Icon::Key),
                                                        BtnVariant::Secondary,
                                                        26.0,
                                                    )
                                                    .clicked()
                                                    {
                                                        actions.push(
                                                            ProvidersAction::OpenKeyDraft(
                                                                target.clone(),
                                                                false,
                                                            ),
                                                        );
                                                    }
                                                    if button(
                                                        ui,
                                                        p,
                                                        "Models",
                                                        Some(Icon::Layers),
                                                        if s.active {
                                                            BtnVariant::SubtleAccent
                                                        } else {
                                                            BtnVariant::Secondary
                                                        },
                                                        26.0,
                                                    )
                                                    .clicked()
                                                    {
                                                        if !s.credential_present && !s.auth_optional
                                                        {
                                                            actions.push(
                                                                ProvidersAction::OpenKeyDraft(
                                                                    target, true,
                                                                ),
                                                            );
                                                        } else {
                                                            actions.push(
                                                                ProvidersAction::OpenModels(target),
                                                            );
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                    });
                            }
                        });
                        ui.add_space(SPACE_2);
                    });
            });
    });

    actions
}

fn labeled_input(
    ui: &mut Ui,
    p: &ColorPalette,
    label: &str,
    value: &mut String,
    hint: &str,
    password: bool,
) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [74.0, 20.0],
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
