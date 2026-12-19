use std::sync::Arc;
use std::sync::mpsc::Sender;

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};
use seadive_intelligence::find_provider_preset;
use seadive_session::{
    ProviderTarget, build_provider_summaries, filter_listed_models, resolve_key_for_provider,
};

use super::render::centered_rect;
use super::{ProviderModalView, TuiState, UiEvent};

pub(crate) fn open_onboarding_modal(state: &mut TuiState) {
    if state.session.is_busy() || state.session.recording.is_some() {
        state
            .session
            .push_log("Finish or stop the current task/recording before opening setup.");
        return;
    }
    let summaries = build_provider_summaries(&state.session.active_config, &state.session.env_keys);
    let selected_provider = summaries.iter().position(|s| s.active).unwrap_or(0);
    let model_id = summaries
        .get(selected_provider)
        .and_then(|s| s.default_model.clone())
        .unwrap_or_else(|| state.session.model.clone());
    state.provider_modal = Some(ProviderModalView::Onboarding {
        step: 0,
        selected_provider,
        summaries,
        custom_name: String::new(),
        custom_base_url: String::new(),
        api_key: String::new(),
        model_id,
        active_field: 0,
        error: None,
    });
}

pub(crate) fn open_provider_modal(state: &mut TuiState) {
    if state.session.is_busy() || state.session.recording.is_some() {
        state
            .session
            .push_log("Finish or stop the current task/recording before switching provider.");
        return;
    }
    let summaries = build_provider_summaries(&state.session.active_config, &state.session.env_keys);
    let active_idx = summaries.iter().position(|s| s.active).unwrap_or(0);
    state.provider_modal = Some(ProviderModalView::Providers {
        selected: active_idx,
        status_msg: None,
        summaries,
    });
}

fn start_models_fetch_view(
    rt: &Arc<tokio::runtime::Runtime>,
    state: &mut TuiState,
    ev_tx: &Sender<UiEvent>,
    target: ProviderTarget,
) {
    let manual_default = if state
        .session
        .active_config
        .intelligence
        .base_url
        .trim_end_matches('/')
        .eq_ignore_ascii_case(target.base_url.trim_end_matches('/'))
    {
        state.session.active_config.intelligence.model.clone()
    } else if let Some(preset) = find_provider_preset(&target.id) {
        preset.default_model.to_string()
    } else {
        state
            .session
            .active_config
            .intelligence
            .custom_providers
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&target.id))
            .and_then(|c| c.default_model.clone())
            .unwrap_or_default()
    };

    let _ = state.session.start_models_fetch(rt, ev_tx, &target);
    state.provider_modal = Some(ProviderModalView::Models {
        provider_id: target.id,
        provider_name: target.name,
        base_url: target.base_url,
        credential_target: target.credential_target,
        auth_optional: target.auth_optional,
        loading: true,
        error: None,
        models: Vec::new(),
        filter: String::new(),
        selected: 0,
        manual_mode: false,
        manual_model: manual_default,
    });
}

fn is_text_char(modifiers: KeyModifiers) -> bool {
    !modifiers.contains(KeyModifiers::CONTROL) && !modifiers.contains(KeyModifiers::ALT)
}

pub(crate) fn handle_provider_modal_key(
    code: KeyCode,
    modifiers: KeyModifiers,
    rt: &Arc<tokio::runtime::Runtime>,
    state: &mut TuiState,
    ev_tx: &Sender<UiEvent>,
) {
    let Some(view) = state.provider_modal.take() else {
        return;
    };

    match view {
        ProviderModalView::Providers {
            mut selected,
            mut status_msg,
            mut summaries,
        } => {
            let total_rows = summaries.len() + 1;
            selected = selected.min(total_rows.saturating_sub(1));

            match code {
                KeyCode::Esc => {}
                KeyCode::Up => {
                    selected = selected.saturating_sub(1);
                    state.provider_modal = Some(ProviderModalView::Providers {
                        selected,
                        status_msg: None,
                        summaries,
                    });
                }
                KeyCode::Down => {
                    if selected + 1 < total_rows {
                        selected += 1;
                    }
                    state.provider_modal = Some(ProviderModalView::Providers {
                        selected,
                        status_msg: None,
                        summaries,
                    });
                }
                KeyCode::Char('a' | 'A' | '+') if is_text_char(modifiers) => {
                    state.provider_modal = Some(ProviderModalView::CustomForm {
                        name: String::new(),
                        base_url: String::new(),
                        api_key: String::new(),
                        active_field: 0,
                        error: None,
                    });
                }
                KeyCode::Char('k' | 'K')
                    if is_text_char(modifiers) && selected < summaries.len() =>
                {
                    let item = &summaries[selected];
                    state.provider_modal = Some(ProviderModalView::ApiKeyPrompt {
                        provider_id: item.id.clone(),
                        provider_name: item.name.clone(),
                        base_url: item.base_url.clone(),
                        credential_target: item.credential_target.clone(),
                        auth_optional: item.auth_optional,
                        input: String::new(),
                        open_models_after: false,
                        error: None,
                    });
                }
                KeyCode::Char('d' | 'D') | KeyCode::Delete
                    if selected < summaries.len()
                        && (code == KeyCode::Delete || is_text_char(modifiers)) =>
                {
                    let item = &summaries[selected];
                    if item.kind == "custom" {
                        match state.session.remove_custom_provider(rt, &item.name) {
                            Ok(removed) => {
                                status_msg =
                                    Some(format!("Removed custom provider `{}`.", removed.name));
                                selected = selected.saturating_sub(1);
                                summaries = build_provider_summaries(
                                    &state.session.active_config,
                                    &state.session.env_keys,
                                );
                            }
                            Err(err) => {
                                status_msg = Some(format!("Failed removing provider: {err}"));
                            }
                        }
                    } else {
                        status_msg = Some("Built-in Top 10 presets cannot be deleted.".to_string());
                    }
                    state.provider_modal = Some(ProviderModalView::Providers {
                        selected,
                        status_msg,
                        summaries,
                    });
                }
                KeyCode::Enter => {
                    if selected >= summaries.len() {
                        state.provider_modal = Some(ProviderModalView::CustomForm {
                            name: String::new(),
                            base_url: String::new(),
                            api_key: String::new(),
                            active_field: 0,
                            error: None,
                        });
                        return;
                    }
                    let item = summaries[selected].clone();
                    if !item.credential_present && !item.auth_optional {
                        state.provider_modal = Some(ProviderModalView::ApiKeyPrompt {
                            provider_id: item.id,
                            provider_name: item.name,
                            base_url: item.base_url,
                            credential_target: item.credential_target,
                            auth_optional: item.auth_optional,
                            input: String::new(),
                            open_models_after: true,
                            error: None,
                        });
                    } else {
                        start_models_fetch_view(
                            rt,
                            state,
                            ev_tx,
                            ProviderTarget {
                                id: item.id,
                                name: item.name,
                                base_url: item.base_url,
                                credential_target: item.credential_target,
                                auth_optional: item.auth_optional,
                            },
                        );
                    }
                }
                _ => {
                    state.provider_modal = Some(ProviderModalView::Providers {
                        selected,
                        status_msg,
                        summaries,
                    });
                }
            }
        }
        ProviderModalView::ApiKeyPrompt {
            provider_id,
            provider_name,
            base_url,
            credential_target,
            auth_optional,
            mut input,
            open_models_after,
            error,
        } => match code {
            KeyCode::Esc => {
                open_provider_modal(state);
            }
            KeyCode::Backspace => {
                input.pop();
                state.provider_modal = Some(ProviderModalView::ApiKeyPrompt {
                    provider_id,
                    provider_name,
                    base_url,
                    credential_target,
                    auth_optional,
                    input,
                    open_models_after,
                    error: None,
                });
            }
            KeyCode::Char(c) if is_text_char(modifiers) => {
                input.push(c);
                state.provider_modal = Some(ProviderModalView::ApiKeyPrompt {
                    provider_id,
                    provider_name,
                    base_url,
                    credential_target,
                    auth_optional,
                    input,
                    open_models_after,
                    error: None,
                });
            }
            KeyCode::Enter => {
                if let Err(err) = state.session.update_api_key(rt, &credential_target, &input) {
                    state.provider_modal = Some(ProviderModalView::ApiKeyPrompt {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        input,
                        open_models_after,
                        error: Some(err.to_string()),
                    });
                    return;
                }
                if open_models_after {
                    start_models_fetch_view(
                        rt,
                        state,
                        ev_tx,
                        ProviderTarget {
                            id: provider_id,
                            name: provider_name,
                            base_url,
                            credential_target,
                            auth_optional,
                        },
                    );
                } else {
                    let summaries = build_provider_summaries(
                        &state.session.active_config,
                        &state.session.env_keys,
                    );
                    state.provider_modal = Some(ProviderModalView::Providers {
                        selected: 0,
                        status_msg: Some(format!("Saved API key for {provider_name}.")),
                        summaries,
                    });
                }
            }
            _ => {
                state.provider_modal = Some(ProviderModalView::ApiKeyPrompt {
                    provider_id,
                    provider_name,
                    base_url,
                    credential_target,
                    auth_optional,
                    input,
                    open_models_after,
                    error,
                });
            }
        },
        ProviderModalView::CustomForm {
            mut name,
            mut base_url,
            mut api_key,
            mut active_field,
            error,
        } => match code {
            KeyCode::Esc => {
                open_provider_modal(state);
            }
            KeyCode::Tab | KeyCode::Down => {
                active_field = (active_field + 1) % 3;
                state.provider_modal = Some(ProviderModalView::CustomForm {
                    name,
                    base_url,
                    api_key,
                    active_field,
                    error: None,
                });
            }
            KeyCode::BackTab | KeyCode::Up => {
                active_field = (active_field + 2) % 3;
                state.provider_modal = Some(ProviderModalView::CustomForm {
                    name,
                    base_url,
                    api_key,
                    active_field,
                    error: None,
                });
            }
            KeyCode::Backspace => {
                match active_field {
                    0 => {
                        name.pop();
                    }
                    1 => {
                        base_url.pop();
                    }
                    _ => {
                        api_key.pop();
                    }
                }
                state.provider_modal = Some(ProviderModalView::CustomForm {
                    name,
                    base_url,
                    api_key,
                    active_field,
                    error: None,
                });
            }
            KeyCode::Char(c) if is_text_char(modifiers) => {
                match active_field {
                    0 => name.push(c),
                    1 => base_url.push(c),
                    _ => api_key.push(c),
                }
                state.provider_modal = Some(ProviderModalView::CustomForm {
                    name,
                    base_url,
                    api_key,
                    active_field,
                    error: None,
                });
            }
            KeyCode::Enter => {
                if active_field == 0 && base_url.trim().is_empty() {
                    state.provider_modal = Some(ProviderModalView::CustomForm {
                        name,
                        base_url,
                        api_key,
                        active_field: 1,
                        error: None,
                    });
                    return;
                }
                match state.session.add_custom_provider(
                    &name,
                    &base_url,
                    None,
                    (!api_key.trim().is_empty()).then_some(api_key.as_str()),
                    false,
                ) {
                    Ok(profile) => {
                        let target = ProviderTarget {
                            id: profile.name.clone(),
                            name: profile.name,
                            base_url: profile.base_url,
                            credential_target: profile.credential_target,
                            auth_optional: profile.auth_optional,
                        };
                        let has_key = resolve_key_for_provider(
                            &state.session.env_keys,
                            &target.base_url,
                            Some(&target.id),
                            &target.credential_target,
                        )
                        .is_some();
                        if !has_key && !target.auth_optional {
                            state.provider_modal = Some(ProviderModalView::ApiKeyPrompt {
                                provider_id: target.id,
                                provider_name: target.name,
                                base_url: target.base_url,
                                credential_target: target.credential_target,
                                auth_optional: target.auth_optional,
                                input: String::new(),
                                open_models_after: true,
                                error: Some(
                                    "Remote endpoint requires an API key (saved profile; enter key now)."
                                        .to_string(),
                                ),
                            });
                        } else {
                            start_models_fetch_view(rt, state, ev_tx, target);
                        }
                    }
                    Err(err) => {
                        state.provider_modal = Some(ProviderModalView::CustomForm {
                            name,
                            base_url,
                            api_key,
                            active_field,
                            error: Some(err.to_string()),
                        });
                    }
                }
            }
            _ => {
                state.provider_modal = Some(ProviderModalView::CustomForm {
                    name,
                    base_url,
                    api_key,
                    active_field,
                    error,
                });
            }
        },
        ProviderModalView::Models {
            provider_id,
            provider_name,
            base_url,
            credential_target,
            auth_optional,
            loading,
            error,
            models,
            mut filter,
            mut selected,
            mut manual_mode,
            mut manual_model,
        } => {
            let filtered_len = filter_listed_models(&models, &filter).len();
            selected = if filtered_len > 0 {
                selected.min(filtered_len - 1)
            } else {
                0
            };
            match code {
                KeyCode::Esc => {
                    if manual_mode {
                        manual_mode = false;
                        state.provider_modal = Some(ProviderModalView::Models {
                            provider_id,
                            provider_name,
                            base_url,
                            credential_target,
                            auth_optional,
                            loading,
                            error,
                            models,
                            filter,
                            selected,
                            manual_mode,
                            manual_model,
                        });
                    } else if !filter.is_empty() {
                        filter.clear();
                        selected = 0;
                        state.provider_modal = Some(ProviderModalView::Models {
                            provider_id,
                            provider_name,
                            base_url,
                            credential_target,
                            auth_optional,
                            loading,
                            error,
                            models,
                            filter,
                            selected,
                            manual_mode,
                            manual_model,
                        });
                    } else {
                        open_provider_modal(state);
                    }
                }
                KeyCode::Tab => {
                    manual_mode = !manual_mode;
                    if manual_mode
                        && manual_model.is_empty()
                        && let Some(m) = filter_listed_models(&models, &filter).get(selected)
                    {
                        manual_model = m.id.clone();
                    }
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
                KeyCode::F(5) => {
                    start_models_fetch_view(
                        rt,
                        state,
                        ev_tx,
                        ProviderTarget {
                            id: provider_id,
                            name: provider_name,
                            base_url,
                            credential_target,
                            auth_optional,
                        },
                    );
                }
                KeyCode::Up if !manual_mode => {
                    selected = selected.saturating_sub(1);
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
                KeyCode::Down if !manual_mode => {
                    if selected + 1 < filtered_len {
                        selected += 1;
                    }
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
                KeyCode::PageUp if !manual_mode => {
                    selected = selected.saturating_sub(10);
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
                KeyCode::PageDown if !manual_mode => {
                    if filtered_len > 0 {
                        selected = (selected + 10).min(filtered_len - 1);
                    }
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
                KeyCode::Backspace => {
                    if manual_mode {
                        manual_model.pop();
                    } else {
                        filter.pop();
                        selected = 0;
                    }
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
                KeyCode::Char(c) if is_text_char(modifiers) => {
                    if manual_mode {
                        manual_model.push(c);
                    } else {
                        filter.push(c);
                        selected = 0;
                    }
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
                KeyCode::Enter => {
                    let chosen = if manual_mode {
                        let m = manual_model.trim().to_string();
                        (!m.is_empty()).then_some(m)
                    } else {
                        filter_listed_models(&models, &filter)
                            .get(selected)
                            .map(|m| m.id.clone())
                    };
                    if let Some(model_id) = chosen {
                        let target = ProviderTarget {
                            id: provider_id.clone(),
                            name: provider_name.clone(),
                            base_url: base_url.clone(),
                            credential_target: credential_target.clone(),
                            auth_optional,
                        };
                        match state
                            .session
                            .activate_provider_and_model(rt, &target, &model_id)
                        {
                            Ok(()) => {
                                state.provider_modal = None;
                            }
                            Err(err) => {
                                state.provider_modal = Some(ProviderModalView::Models {
                                    provider_id,
                                    provider_name,
                                    base_url,
                                    credential_target,
                                    auth_optional,
                                    loading,
                                    error: Some(err.to_string()),
                                    models,
                                    filter,
                                    selected,
                                    manual_mode,
                                    manual_model,
                                });
                            }
                        }
                    } else {
                        state.provider_modal = Some(ProviderModalView::Models {
                            provider_id,
                            provider_name,
                            base_url,
                            credential_target,
                            auth_optional,
                            loading,
                            error,
                            models,
                            filter,
                            selected,
                            manual_mode,
                            manual_model,
                        });
                    }
                }
                _ => {
                    state.provider_modal = Some(ProviderModalView::Models {
                        provider_id,
                        provider_name,
                        base_url,
                        credential_target,
                        auth_optional,
                        loading,
                        error,
                        models,
                        filter,
                        selected,
                        manual_mode,
                        manual_model,
                    });
                }
            }
        }
        ProviderModalView::Onboarding {
            mut step,
            mut selected_provider,
            summaries,
            mut custom_name,
            mut custom_base_url,
            mut api_key,
            mut model_id,
            mut active_field,
            mut error,
        } => {
            let modes = [
                seadive_safety::ApprovalMode::Confirm,
                seadive_safety::ApprovalMode::AutoUi,
                seadive_safety::ApprovalMode::Guide,
                seadive_safety::ApprovalMode::FullAuto,
            ];
            let total_rows = summaries.len() + 1;
            let is_custom = selected_provider >= summaries.len();
            match step {
                0 => match code {
                    KeyCode::Esc => {}
                    KeyCode::Char('1') => {
                        state.session.approval_mode = modes[0];
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Char('2') => {
                        state.session.approval_mode = modes[1];
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Char('3') => {
                        state.session.approval_mode = modes[2];
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Char('4') => {
                        state.session.approval_mode = modes[3];
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Up | KeyCode::Down => {
                        let _ = state.session.cycle_approval_mode();
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Enter => {
                        step = 1;
                        error = None;
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error,
                        });
                    }
                    _ => {
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error,
                        });
                    }
                },
                1 => match code {
                    KeyCode::Esc => {
                        step = 0;
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Up => {
                        selected_provider = selected_provider.saturating_sub(1);
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Down => {
                        if selected_provider + 1 < total_rows {
                            selected_provider += 1;
                        }
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    KeyCode::Enter => {
                        if let Some(item) = summaries.get(selected_provider) {
                            model_id = item.default_model.clone().unwrap_or_default();
                        } else {
                            model_id.clear();
                        }
                        api_key.clear();
                        active_field = 0;
                        step = 2;
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error: None,
                        });
                    }
                    _ => {
                        state.provider_modal = Some(ProviderModalView::Onboarding {
                            step,
                            selected_provider,
                            summaries,
                            custom_name,
                            custom_base_url,
                            api_key,
                            model_id,
                            active_field,
                            error,
                        });
                    }
                },
                _ => {
                    let field_count = if is_custom { 4 } else { 2 };
                    active_field %= field_count;
                    match code {
                        KeyCode::Esc => {
                            step = 1;
                            state.provider_modal = Some(ProviderModalView::Onboarding {
                                step,
                                selected_provider,
                                summaries,
                                custom_name,
                                custom_base_url,
                                api_key,
                                model_id,
                                active_field,
                                error: None,
                            });
                        }
                        KeyCode::Tab | KeyCode::Down => {
                            active_field = (active_field + 1) % field_count;
                            state.provider_modal = Some(ProviderModalView::Onboarding {
                                step,
                                selected_provider,
                                summaries,
                                custom_name,
                                custom_base_url,
                                api_key,
                                model_id,
                                active_field,
                                error,
                            });
                        }
                        KeyCode::Up => {
                            active_field = (active_field + field_count - 1) % field_count;
                            state.provider_modal = Some(ProviderModalView::Onboarding {
                                step,
                                selected_provider,
                                summaries,
                                custom_name,
                                custom_base_url,
                                api_key,
                                model_id,
                                active_field,
                                error,
                            });
                        }
                        KeyCode::Backspace => {
                            let target_buf = match (is_custom, active_field) {
                                (true, 0) => &mut custom_name,
                                (true, 1) => &mut custom_base_url,
                                (true, 2) | (false, 0) => &mut api_key,
                                _ => &mut model_id,
                            };
                            target_buf.pop();
                            state.provider_modal = Some(ProviderModalView::Onboarding {
                                step,
                                selected_provider,
                                summaries,
                                custom_name,
                                custom_base_url,
                                api_key,
                                model_id,
                                active_field,
                                error: None,
                            });
                        }
                        KeyCode::Char(c) if is_text_char(modifiers) => {
                            let target_buf = match (is_custom, active_field) {
                                (true, 0) => &mut custom_name,
                                (true, 1) => &mut custom_base_url,
                                (true, 2) | (false, 0) => &mut api_key,
                                _ => &mut model_id,
                            };
                            target_buf.push(c);
                            state.provider_modal = Some(ProviderModalView::Onboarding {
                                step,
                                selected_provider,
                                summaries,
                                custom_name,
                                custom_base_url,
                                api_key,
                                model_id,
                                active_field,
                                error: None,
                            });
                        }
                        KeyCode::Enter => {
                            let model = model_id.trim().to_string();
                            if model.is_empty() {
                                error = Some("Model ID must not be empty.".to_string());
                                state.provider_modal = Some(ProviderModalView::Onboarding {
                                    step,
                                    selected_provider,
                                    summaries,
                                    custom_name,
                                    custom_base_url,
                                    api_key,
                                    model_id,
                                    active_field,
                                    error,
                                });
                                return;
                            }
                            let save_res: anyhow::Result<()> = (|| {
                                if is_custom {
                                    let trimmed_key = api_key.trim();
                                    let profile = state.session.add_custom_provider(
                                        &custom_name,
                                        &custom_base_url,
                                        Some(&model),
                                        (!trimmed_key.is_empty()).then_some(trimmed_key),
                                        false,
                                    )?;
                                    state.session.activate_provider_and_model(
                                        rt,
                                        &ProviderTarget {
                                            id: profile.name.clone(),
                                            name: profile.name,
                                            base_url: profile.base_url,
                                            credential_target: profile.credential_target,
                                            auth_optional: profile.auth_optional,
                                        },
                                        &model,
                                    )
                                } else {
                                    let item = &summaries[selected_provider];
                                    let trimmed_key = api_key.trim();
                                    if !trimmed_key.is_empty() {
                                        state.session.update_api_key(
                                            rt,
                                            &item.credential_target,
                                            trimmed_key,
                                        )?;
                                    }
                                    let key_ok = !trimmed_key.is_empty()
                                        || item.credential_present
                                        || item.auth_optional;
                                    if !key_ok {
                                        anyhow::bail!(
                                            "Enter an API key for {} (or press Esc to skip).",
                                            item.name
                                        );
                                    }
                                    state.session.activate_provider_and_model(
                                        rt,
                                        &ProviderTarget {
                                            id: item.id.clone(),
                                            name: item.name.clone(),
                                            base_url: item.base_url.clone(),
                                            credential_target: item.credential_target.clone(),
                                            auth_optional: item.auth_optional,
                                        },
                                        &model,
                                    )
                                }
                            })();
                            match save_res {
                                Ok(()) => {
                                    state.session.push_log(format!(
                                        "Setup complete: {} ({}) ready.",
                                        state.session.provider_label, state.session.model
                                    ));
                                }
                                Err(err) => {
                                    state.provider_modal = Some(ProviderModalView::Onboarding {
                                        step,
                                        selected_provider,
                                        summaries,
                                        custom_name,
                                        custom_base_url,
                                        api_key,
                                        model_id,
                                        active_field,
                                        error: Some(err.to_string()),
                                    });
                                }
                            }
                        }
                        _ => {
                            state.provider_modal = Some(ProviderModalView::Onboarding {
                                step,
                                selected_provider,
                                summaries,
                                custom_name,
                                custom_base_url,
                                api_key,
                                model_id,
                                active_field,
                                error,
                            });
                        }
                    }
                }
            }
        }
    }
}

pub(crate) fn draw_provider_modal(
    f: &mut ratatui::Frame<'_>,
    area: Rect,
    state: &TuiState,
    modal: &ProviderModalView,
) {
    let popup = centered_rect(86, 76, area);
    f.render_widget(Clear, popup);

    match modal {
        ProviderModalView::Providers {
            selected,
            status_msg,
            summaries,
        } => {
            let inner = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(5), Constraint::Length(3)])
                .margin(1)
                .split(popup);

            f.render_widget(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan))
                    .title("Providers (Top 10 Compatible + Custom Saved)"),
                popup,
            );

            let visible_rows = inner[0].height as usize;
            let total_rows = summaries.len() + 1;
            let sel = (*selected).min(total_rows.saturating_sub(1));
            let offset = sel.saturating_sub(visible_rows.saturating_sub(1));

            let mut items: Vec<ListItem<'_>> = summaries
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible_rows)
                .map(|(i, s)| {
                    let marker = if s.active { "*" } else { " " };
                    let kind_tag = if s.kind == "custom" { "[Custom] " } else { "" };
                    let key_tag = if s.credential_present {
                        "Key OK"
                    } else if s.auth_optional {
                        "Local/Opt"
                    } else {
                        "No Key"
                    };
                    let text = format!(
                        "{marker} {kind_tag}{:<18} | {:<9} | {}",
                        s.name, key_tag, s.base_url
                    );
                    let style = if i == sel {
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::Cyan)
                            .add_modifier(Modifier::BOLD)
                    } else if s.active {
                        Style::default().fg(Color::Green)
                    } else {
                        Style::default().fg(Color::White)
                    };
                    ListItem::new(Line::from(Span::styled(text, style)))
                })
                .collect();

            if items.len() < visible_rows && offset <= summaries.len() {
                let add_style = if sel == summaries.len() {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Yellow)
                };
                items.push(ListItem::new(Line::from(Span::styled(
                    "  + Add Custom Provider (endpoint, optional API key, saved name)...",
                    add_style,
                ))));
            }

            f.render_widget(List::new(items), inner[0]);
            let footer_text = status_msg.as_deref().unwrap_or(
                "[Up/Down] Select | [Enter] List Compatible Models | [A] Add Custom | [K] Set API Key | [D] Remove Custom | [Esc] Close",
            );
            f.render_widget(
                Paragraph::new(footer_text)
                    .style(Style::default().fg(Color::DarkGray))
                    .wrap(Wrap { trim: true }),
                inner[1],
            );
        }
        ProviderModalView::ApiKeyPrompt {
            provider_name,
            credential_target,
            input,
            error,
            ..
        } => {
            let masked = "*".repeat(input.chars().count());
            let mut lines = vec![
                Line::from(format!("Provider: {provider_name}")),
                Line::from(format!(
                    "Stored securely in Windows Credential Manager (`{credential_target}`)"
                )),
                Line::from(""),
                Line::from(Span::styled(
                    format!("API Key: {masked}_"),
                    Style::default().fg(Color::Yellow),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    err.as_str(),
                    Style::default().fg(Color::LightRed),
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "[Enter] Save Key    [Esc] Back",
                Style::default().fg(Color::Green),
            )));
            f.render_widget(
                Paragraph::new(lines).wrap(Wrap { trim: true }).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Yellow))
                        .title("Set Provider API Key"),
                ),
                popup,
            );
        }
        ProviderModalView::CustomForm {
            name,
            base_url,
            api_key,
            active_field,
            error,
        } => {
            let f_style = |idx: usize| {
                if *active_field == idx {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                }
            };
            let masked_key = "*".repeat(api_key.chars().count());
            let mut lines = vec![
                Line::from(
                    "Save any OpenAI-compatible remote HTTPS or local endpoint (e.g. LM Studio, vLLM, Cerebras):",
                ),
                Line::from(""),
                Line::from(Span::styled(
                    format!(
                        "{} Name:         {}",
                        if *active_field == 0 { ">" } else { " " },
                        name
                    ),
                    f_style(0),
                )),
                Line::from(Span::styled(
                    format!(
                        "{} Base URL:     {}",
                        if *active_field == 1 { ">" } else { " " },
                        base_url
                    ),
                    f_style(1),
                )),
                Line::from(Span::styled(
                    format!(
                        "{} API Key (opt): {}",
                        if *active_field == 2 { ">" } else { " " },
                        masked_key
                    ),
                    f_style(2),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "Example local URL: http://localhost:1234/v1 (leave API Key blank if local)",
                    Style::default().fg(Color::DarkGray),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled(
                    err.as_str(),
                    Style::default().fg(Color::LightRed),
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "[Tab / Up / Down] Switch Field   [Enter] Save & List Models   [Esc] Back",
                Style::default().fg(Color::Green),
            )));
            f.render_widget(
                Paragraph::new(lines).wrap(Wrap { trim: true }).block(
                    Block::default()
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(Color::Yellow))
                        .title("Add Custom OpenAI-Compatible Provider"),
                ),
                popup,
            );
        }
        ProviderModalView::Models {
            provider_name,
            base_url,
            loading,
            error,
            models,
            filter,
            selected,
            manual_mode,
            manual_model,
            ..
        } => {
            let inner = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3),
                    Constraint::Min(4),
                    Constraint::Length(3),
                ])
                .margin(1)
                .split(popup);

            f.render_widget(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan))
                    .title(format!("Compatible Models — {provider_name} ({base_url})")),
                popup,
            );

            let filtered = filter_listed_models(models, filter);
            let top_lines = if *manual_mode {
                vec![
                    Line::from(Span::styled(
                        format!("Manual Model ID: {manual_model}_"),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )),
                    Line::from(Span::styled(
                        "Type exact model ID and press [Enter], or press [Tab] to return to listed models.",
                        Style::default().fg(Color::DarkGray),
                    )),
                ]
            } else {
                vec![
                    Line::from(Span::styled(
                        format!(
                            "Filter: {filter}_   ({} of {} compatible models)",
                            filtered.len(),
                            models.len()
                        ),
                        Style::default().fg(Color::Cyan),
                    )),
                    Line::from(Span::styled(
                        error.as_deref().unwrap_or(if *loading {
                            "Fetching /models from provider..."
                        } else {
                            "Type to filter listed models."
                        }),
                        Style::default().fg(if error.is_some() {
                            Color::LightRed
                        } else {
                            Color::DarkGray
                        }),
                    )),
                ]
            };
            f.render_widget(
                Paragraph::new(top_lines).wrap(Wrap { trim: true }),
                inner[0],
            );

            let visible_rows = inner[1].height as usize;
            let sel = (*selected).min(filtered.len().saturating_sub(1));
            let offset = sel.saturating_sub(visible_rows.saturating_sub(1));
            let items: Vec<ListItem<'_>> = filtered
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible_rows)
                .map(|(i, m)| {
                    let mut tags = Vec::new();
                    if m.supports_vision == Some(true) {
                        tags.push("vision".to_string());
                    }
                    if let Some(ctx) = m.context_length {
                        tags.push(format!("{}k ctx", ctx / 1000));
                    }
                    let tag_str = if tags.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", tags.join(", "))
                    };
                    let label = match &m.display_name {
                        Some(dn) => format!("{} ({dn}){tag_str}", m.id),
                        None => format!("{}{tag_str}", m.id),
                    };
                    let style = if !*manual_mode && i == sel {
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::Cyan)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::White)
                    };
                    ListItem::new(Line::from(Span::styled(label, style)))
                })
                .collect();
            f.render_widget(List::new(items), inner[1]);

            f.render_widget(
                Paragraph::new(
                    "[Up/Down/PgUp/PgDn] Select | [Enter] Activate | [Tab] Manual Model | [F5] Refresh | [Esc] Back",
                )
                .style(Style::default().fg(Color::DarkGray))
                .wrap(Wrap { trim: true }),
                inner[2],
            );
        }
        ProviderModalView::Onboarding {
            step,
            selected_provider,
            summaries,
            custom_name,
            custom_base_url,
            api_key,
            model_id,
            active_field,
            error,
        } => {
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(format!("Seadive First-Run Setup (Step {} of 3)", step + 1));
            match *step {
                0 => {
                    let modes = [
                        (
                            "1",
                            seadive_safety::ApprovalMode::Confirm,
                            "Prompt on modifying actions (recommended)",
                        ),
                        (
                            "2",
                            seadive_safety::ApprovalMode::AutoUi,
                            "Auto-approve UI clicks; prompt on files/processes",
                        ),
                        (
                            "3",
                            seadive_safety::ApprovalMode::Guide,
                            "Show step-by-step overlays without clicking",
                        ),
                        (
                            "4",
                            seadive_safety::ApprovalMode::FullAuto,
                            "Run validated actions without prompts",
                        ),
                    ];
                    let mut lines = vec![
                        Line::from(Span::styled(
                            "Welcome to Seadive!",
                            Style::default()
                                .fg(Color::Cyan)
                                .add_modifier(Modifier::BOLD),
                        )),
                        Line::from(
                            "No API keys, credentials, or user data are bundled with Seadive.",
                        ),
                        Line::from(
                            "Your keys stay encrypted in Windows Credential Manager (never in config.toml).",
                        ),
                        Line::from(""),
                        Line::from(Span::styled(
                            "Choose default safety approval mode:",
                            Style::default().fg(Color::Yellow),
                        )),
                    ];
                    for (num, mode, desc) in modes {
                        let active = state.session.approval_mode == mode;
                        lines.push(Line::from(Span::styled(
                            format!(
                                "{} [{num}] {:<10} — {desc}",
                                if active { ">" } else { " " },
                                mode.label()
                            ),
                            if active {
                                Style::default()
                                    .fg(Color::Black)
                                    .bg(Color::Cyan)
                                    .add_modifier(Modifier::BOLD)
                            } else {
                                Style::default().fg(Color::White)
                            },
                        )));
                    }
                    lines.push(Line::from(""));
                    lines.push(Line::from(Span::styled(
                        "[1-4 / Up/Down] Mode   [Enter] Next: Connect Provider   [Esc] Skip Setup",
                        Style::default().fg(Color::Green),
                    )));
                    f.render_widget(
                        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
                        popup,
                    );
                }
                1 => {
                    let inner = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([Constraint::Min(4), Constraint::Length(2)])
                        .margin(1)
                        .split(popup);
                    f.render_widget(block, popup);
                    let visible_rows = inner[0].height as usize;
                    let total_rows = summaries.len() + 1;
                    let sel = (*selected_provider).min(total_rows.saturating_sub(1));
                    let offset = sel.saturating_sub(visible_rows.saturating_sub(1));
                    let mut items: Vec<ListItem<'_>> = summaries
                        .iter()
                        .enumerate()
                        .skip(offset)
                        .take(visible_rows)
                        .map(|(i, s)| {
                            let status = if s.credential_present {
                                "key OK"
                            } else if s.auth_optional {
                                "local/opt"
                            } else {
                                "needs key"
                            };
                            let text = format!("{:<16} | {:<9} | {}", s.name, status, s.base_url);
                            let style = if i == sel {
                                Style::default()
                                    .fg(Color::Black)
                                    .bg(Color::Cyan)
                                    .add_modifier(Modifier::BOLD)
                            } else {
                                Style::default().fg(Color::White)
                            };
                            ListItem::new(Line::from(Span::styled(text, style)))
                        })
                        .collect();
                    if items.len() < visible_rows && offset <= summaries.len() {
                        let style = if sel == summaries.len() {
                            Style::default()
                                .fg(Color::Black)
                                .bg(Color::Yellow)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(Color::Yellow)
                        };
                        items.push(ListItem::new(Line::from(Span::styled(
                            "+ Custom OpenAI-compatible endpoint (LM Studio, vLLM, etc.)",
                            style,
                        ))));
                    }
                    f.render_widget(List::new(items), inner[0]);
                    f.render_widget(
                        Paragraph::new("[Up/Down] Select Provider   [Enter] Next   [Esc] Back")
                            .style(Style::default().fg(Color::DarkGray)),
                        inner[1],
                    );
                }
                _ => {
                    let is_custom = *selected_provider >= summaries.len();
                    let f_style = |idx: usize| {
                        if *active_field == idx {
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(Color::White)
                        }
                    };
                    let masked = "*".repeat(api_key.chars().count());
                    let mut lines = Vec::new();
                    if is_custom {
                        lines.push(Line::from(
                            "Configure custom OpenAI-compatible endpoint (API key optional for localhost):",
                        ));
                        lines.push(Line::from(""));
                        lines.push(Line::from(Span::styled(
                            format!(
                                "{} Name:         {custom_name}",
                                if *active_field == 0 { ">" } else { " " }
                            ),
                            f_style(0),
                        )));
                        lines.push(Line::from(Span::styled(
                            format!(
                                "{} Base URL:     {custom_base_url}",
                                if *active_field == 1 { ">" } else { " " }
                            ),
                            f_style(1),
                        )));
                        lines.push(Line::from(Span::styled(
                            format!(
                                "{} API Key:      {masked}",
                                if *active_field == 2 { ">" } else { " " }
                            ),
                            f_style(2),
                        )));
                        lines.push(Line::from(Span::styled(
                            format!(
                                "{} Model ID:     {model_id}",
                                if *active_field == 3 { ">" } else { " " }
                            ),
                            f_style(3),
                        )));
                    } else if let Some(item) = summaries.get(*selected_provider) {
                        lines.push(Line::from(format!(
                            "Provider: {} ({})",
                            item.name, item.base_url
                        )));
                        let hint = if item.credential_present {
                            "Key already configured — leave blank to keep."
                        } else if item.auth_optional {
                            "API key optional for local endpoint."
                        } else {
                            "Stored encrypted in Windows Credential Manager."
                        };
                        lines.push(Line::from(Span::styled(
                            hint,
                            Style::default().fg(Color::DarkGray),
                        )));
                        lines.push(Line::from(""));
                        lines.push(Line::from(Span::styled(
                            format!(
                                "{} API Key:      {masked}",
                                if *active_field == 0 { ">" } else { " " }
                            ),
                            f_style(0),
                        )));
                        lines.push(Line::from(Span::styled(
                            format!(
                                "{} Model ID:     {model_id}",
                                if *active_field == 1 { ">" } else { " " }
                            ),
                            f_style(1),
                        )));
                    }
                    if let Some(err) = error {
                        lines.push(Line::from(""));
                        lines.push(Line::from(Span::styled(
                            err.as_str(),
                            Style::default().fg(Color::LightRed),
                        )));
                    }
                    lines.push(Line::from(""));
                    lines.push(Line::from(Span::styled(
                        "[Tab/Up/Down] Switch Field   [Enter] Save & Start   [Esc] Back",
                        Style::default().fg(Color::Green),
                    )));
                    lines.push(Line::from(Span::styled(
                        "Optional later: [F3] Download Moonshine CPU voice STT (~192 MB).",
                        Style::default().fg(Color::DarkGray),
                    )));
                    f.render_widget(
                        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
                        popup,
                    );
                }
            }
        }
    }
}
