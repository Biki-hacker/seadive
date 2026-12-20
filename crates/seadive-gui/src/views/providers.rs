use eframe::egui::{
    self, Align, Align2, CornerRadius, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    TextEdit, Ui, vec2,
};
use seadive_intelligence::ListedModel;
use seadive_session::{ProviderSummary, ProviderTarget, filter_listed_models};

use crate::components::{
    BtnVariant, badge, button, centered_column, hairline, icon_button, recessed_well, surface_card,
    surface_card_accent, toggle_switch,
};
use crate::icons::{Icon, paint_icon};
use crate::theme::{font_body, font_mono, font_semibold, text_caption, text_mono, text_secondary};
use crate::tokens::{ColorPalette, MAX_READING_WIDTH, RADIUS_SM, RADIUS_XL, SPACE_2, SPACE_3};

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
    pub name: String,
    pub input: String,
    pub open_models_after: bool,
    pub rename_key_id: Option<u64>,
    pub rename_input: String,
    pub confirm_delete_id: Option<u64>,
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
    AddApiKey,
    CancelApiKey,
    CommitRenameKey {
        credential_target: String,
        key_id: u64,
        new_name: String,
    },
    ToggleKeyEnabled {
        credential_target: String,
        key_id: u64,
        enabled: bool,
    },
    MoveKey {
        credential_target: String,
        key_id: u64,
        delta: isize,
    },
    DeleteKey {
        credential_target: String,
        key_id: u64,
    },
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
                "Shared encrypted local key store (keys.dpapi, Windows DPAPI) for GUI & CLI. Enabled keys fail over in order.",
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
                                    "Optional for localhost (saved in keys.dpapi)",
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
                            let cred_target = draft.target.credential_target.clone();
                            let saved_keys = summaries
                                .iter()
                                .find(|s| s.credential_target.eq_ignore_ascii_case(&cred_target))
                                .map(|s| s.keys.as_slice())
                                .unwrap_or(&[]);
                            render_key_manager_card(ui, p, draft, saved_keys, &mut actions);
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
                                                    if !s.keys.is_empty() {
                                                        let lbl = format!(
                                                            "{}/{} Keys",
                                                            s.enabled_key_count,
                                                            s.keys.len()
                                                        );
                                                        badge(
                                                            ui,
                                                            p,
                                                            &lbl,
                                                            if s.enabled_key_count > 0 {
                                                                p.success
                                                            } else {
                                                                p.error
                                                            },
                                                        );
                                                    } else if s.credential_present {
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
                                                    let key_btn_label = if s.keys.is_empty() {
                                                        "Keys"
                                                    } else {
                                                        "Manage Keys"
                                                    };
                                                    if button(
                                                        ui,
                                                        p,
                                                        key_btn_label,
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

fn render_key_manager_card(
    ui: &mut Ui,
    p: &ColorPalette,
    draft: &mut ApiKeyDraft,
    saved_keys: &[seadive_session::ProviderKeyMeta],
    actions: &mut Vec<ProvidersAction>,
) {
    let cred_target = draft.target.credential_target.clone();
    surface_card_accent(ui, p, p.accent, Margin::same(16), |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(format!("API Keys — {}", draft.target.name))
                        .font(font_semibold(13.5))
                        .color(p.text_primary),
                );
                ui.label(text_caption(
                    "Encrypted with Windows DPAPI (keys.dpapi) and shared with CLI. Enabled keys are tried in order from top to bottom on quota/error responses.",
                    p.text_muted,
                ));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, p, "Close", Some(Icon::Close), BtnVariant::Ghost, 26.0).clicked() {
                    actions.push(ProvidersAction::CancelApiKey);
                }
            });
        });
        ui.add_space(SPACE_2);

        if saved_keys.is_empty() {
            ui.label(text_secondary(
                "No API keys saved yet for this provider. Add your first key below.",
                p.text_muted,
            ));
        } else {
            let count = saved_keys.len();
            for (idx, k) in saved_keys.iter().enumerate() {
                if idx > 0 {
                    hairline(ui, p);
                }
                ui.horizontal(|ui| {
                    ui.label(text_mono(format!("#{}", idx + 1), p.text_muted));
                    if draft.rename_key_id == Some(k.id) {
                        recessed_well(ui, p, true, RADIUS_SM, Margin::symmetric(8, 3), |ui| {
                            let te = ui.add_sized(
                                [140.0, 20.0],
                                TextEdit::singleline(&mut draft.rename_input)
                                    .frame(egui::Frame::new())
                                    .font(font_body(12.0)),
                            );
                            if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                let next = draft.rename_input.trim().to_string();
                                if !next.is_empty() {
                                    actions.push(ProvidersAction::CommitRenameKey {
                                        credential_target: cred_target.clone(),
                                        key_id: k.id,
                                        new_name: next,
                                    });
                                }
                                draft.rename_key_id = None;
                            }
                        });
                        if button(ui, p, "Save", Some(Icon::Check), BtnVariant::Primary, 24.0)
                            .clicked()
                        {
                            let next = draft.rename_input.trim().to_string();
                            if !next.is_empty() {
                                actions.push(ProvidersAction::CommitRenameKey {
                                    credential_target: cred_target.clone(),
                                    key_id: k.id,
                                    new_name: next,
                                });
                            }
                            draft.rename_key_id = None;
                        }
                        if button(ui, p, "Cancel", None, BtnVariant::Ghost, 24.0).clicked() {
                            draft.rename_key_id = None;
                        }
                    } else {
                        ui.label(RichText::new(&k.name).font(font_semibold(12.5)).color(
                            if k.enabled {
                                p.text_primary
                            } else {
                                p.text_muted
                            },
                        ));
                        ui.label(text_mono(&k.masked, p.text_muted));
                        if button(ui, p, "Rename", None, BtnVariant::Ghost, 24.0).clicked() {
                            draft.rename_key_id = Some(k.id);
                            draft.rename_input = k.name.clone();
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if draft.confirm_delete_id == Some(k.id) {
                            if button(ui, p, "Cancel", None, BtnVariant::Ghost, 24.0).clicked() {
                                draft.confirm_delete_id = None;
                            }
                            if button(
                                ui,
                                p,
                                "Delete",
                                Some(Icon::Trash),
                                BtnVariant::DangerSolid,
                                24.0,
                            )
                            .clicked()
                            {
                                actions.push(ProvidersAction::DeleteKey {
                                    credential_target: cred_target.clone(),
                                    key_id: k.id,
                                });
                                draft.confirm_delete_id = None;
                            }
                        } else if icon_button(ui, p, Icon::Trash, false, "Delete key").clicked() {
                            draft.confirm_delete_id = Some(k.id);
                        }

                        ui.add_enabled_ui(idx + 1 < count, |ui| {
                            if icon_button(
                                ui,
                                p,
                                Icon::ChevronDown,
                                false,
                                "Move down (lower priority)",
                            )
                            .clicked()
                            {
                                actions.push(ProvidersAction::MoveKey {
                                    credential_target: cred_target.clone(),
                                    key_id: k.id,
                                    delta: 1,
                                });
                            }
                        });
                        ui.add_enabled_ui(idx > 0, |ui| {
                            if icon_button(
                                ui,
                                p,
                                Icon::ChevronUp,
                                false,
                                "Move up (higher priority)",
                            )
                            .clicked()
                            {
                                actions.push(ProvidersAction::MoveKey {
                                    credential_target: cred_target.clone(),
                                    key_id: k.id,
                                    delta: -1,
                                });
                            }
                        });

                        let tip = if k.enabled {
                            "Enabled — click to turn off"
                        } else {
                            "Disabled — click to turn on"
                        };
                        if toggle_switch(ui, p, k.enabled, tip).clicked() {
                            actions.push(ProvidersAction::ToggleKeyEnabled {
                                credential_target: cred_target.clone(),
                                key_id: k.id,
                                enabled: !k.enabled,
                            });
                        }
                    });
                });
                ui.add_space(4.0);
            }
        }

        ui.add_space(SPACE_2);
        hairline(ui, p);
        ui.add_space(SPACE_2);
        ui.label(
            RichText::new("Add API Key")
                .font(font_semibold(12.5))
                .color(p.text_secondary),
        );
        ui.add_space(4.0);
        labeled_input(
            ui,
            p,
            "Label",
            &mut draft.name,
            "Optional name (e.g. Personal, Backup)",
            false,
        );
        ui.add_space(6.0);
        labeled_input(ui, p, "API Key", &mut draft.input, "sk-…", true);
        if let Some(err) = &draft.error {
            ui.add_space(6.0);
            ui.label(text_secondary(err, p.error));
        }
        ui.add_space(SPACE_2);
        ui.horizontal(|ui| {
            if button(
                ui,
                p,
                "Add Key",
                Some(Icon::Plus),
                BtnVariant::Primary,
                28.0,
            )
            .clicked()
            {
                actions.push(ProvidersAction::AddApiKey);
            }
            if button(ui, p, "Done", None, BtnVariant::Ghost, 28.0).clicked() {
                actions.push(ProvidersAction::CancelApiKey);
            }
        });
    });
}

/// Popup modal shown when the user tries to toggle off the last enabled API key for a provider.
pub fn render_last_enabled_key_modal(ctx: &egui::Context, p: &ColorPalette) -> bool {
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("last_key_scrim"))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.painter().rect_filled(rect, 0.0, p.bg_scrim);
        });

    let mut dismissed = false;
    let modal_w = (screen.width() - 48.0).clamp(300.0, 440.0);
    egui::Area::new(egui::Id::unique("last_key_modal_card"))
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.bg_modal)
                .stroke(Stroke::new(1.0, p.warning))
                .corner_radius(CornerRadius::same(RADIUS_XL))
                .shadow(egui::epaint::Shadow {
                    offset: [0, 14],
                    blur: 32,
                    spread: 0,
                    color: p.shadow_ambient,
                })
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(modal_w);
                    ui.horizontal(|ui| {
                        let (ir, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
                        paint_icon(
                            ui.painter(),
                            ir.shrink(3.0),
                            Icon::AlertTriangle,
                            p.warning,
                            1.8,
                        );
                        ui.label(
                            RichText::new("Cannot Disable Last Key")
                                .font(font_semibold(15.0))
                                .color(p.text_primary),
                        );
                    });
                    ui.add_space(SPACE_2);
                    ui.add(
                        egui::Label::new(text_secondary(
                            "At least one API key must remain toggled on for this provider. Add or enable another key first before disabling this one.",
                            p.text_secondary,
                        ))
                        .wrap(),
                    );
                    ui.add_space(SPACE_3);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, p, "OK", Some(Icon::Check), BtnVariant::Primary, 28.0)
                            .clicked()
                            || ui.input(|i| {
                                i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter)
                            })
                        {
                            dismissed = true;
                        }
                    });
                });
        });
    dismissed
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
