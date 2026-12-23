use std::sync::Arc;
use std::sync::mpsc::Sender;

use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};
use seadive_intelligence::{
    download_icon_detect_model, find_provider_preset, resolve_icon_detect_model_path,
    supported_thinking_modes,
};
use seadive_session::{
    KeyStoreError, ProviderKeyMeta, ProviderTarget, build_provider_summaries_at,
    check_latest_release, filter_listed_models, install_release_update, list_provider_keys,
    prepare_moonshine_model, resolve_keys_for_provider_at, resolve_keys_path,
};

use super::render::centered_rect;
use super::{KeyManagerSubMode, ProviderModalView, TuiState, TuiUpdateEvent, UiEvent};

const SETTINGS_ROW_COUNT: usize = 14;

fn spawn_icon_detect_download(rt: &Arc<tokio::runtime::Runtime>, state: &mut TuiState) {
    if state.icon_detect_installed {
        state.icon_status_msg = Some("Icon Detection ONNX is already installed.".to_string());
        return;
    }
    if state.icon_downloading {
        state.icon_status_msg =
            Some("Icon Detection ONNX download already in progress.".to_string());
        return;
    }
    let Some(tx) = state.update_tx.clone() else {
        state.icon_status_msg =
            Some("Download unavailable (update channel not ready).".to_string());
        return;
    };
    state.icon_downloading = true;
    state.icon_status_msg = Some("Downloading Icon Detection ONNX (~3.08 MiB)...".to_string());
    let dest =
        resolve_icon_detect_model_path(state.session.active_config.paths.data_dir.as_deref());
    rt.spawn(async move {
        let res = download_icon_detect_model(&dest, &seadive_runtime::CancelToken::new())
            .await
            .map_err(|e| e.to_string());
        let _ = tx.send(TuiUpdateEvent::IconDetectFinished(res));
    });
}

fn load_provider_keys_for_state(state: &TuiState, credential_target: &str) -> Vec<ProviderKeyMeta> {
    resolve_keys_path(state.session.config_path.as_deref())
        .and_then(|p| list_provider_keys(&p, credential_target).ok())
        .unwrap_or_default()
}

fn open_manage_keys_modal(
    state: &mut TuiState,
    target: ProviderTarget,
    open_models_after: bool,
    start_in_add: bool,
    error: Option<String>,
) {
    let keys = load_provider_keys_for_state(state, &target.credential_target);
    let sub_mode = if start_in_add || keys.is_empty() {
        KeyManagerSubMode::Add {
            name: String::new(),
            secret: String::new(),
            active_field: 1,
        }
    } else {
        KeyManagerSubMode::List
    };
    state.provider_modal = Some(ProviderModalView::ManageKeys {
        provider_id: target.id,
        provider_name: target.name,
        base_url: target.base_url,
        credential_target: target.credential_target,
        auth_optional: target.auth_optional,
        keys,
        selected: 0,
        sub_mode,
        open_models_after,
        error,
    });
}

pub(crate) fn open_settings_modal(state: &mut TuiState) {
    state.refresh_icon_status();
    state.provider_modal = Some(ProviderModalView::Settings { selected: 0 });
}

fn cycle_log_level(cur: seadive_core::LogLevel, forward: bool) -> seadive_core::LogLevel {
    use seadive_core::LogLevel::*;
    let order = [Error, Warn, Info, Debug];
    let idx = order.iter().position(|&l| l == cur).unwrap_or(2);
    let next = if forward {
        (idx + 1) % order.len()
    } else {
        (idx + order.len() - 1) % order.len()
    };
    order[next]
}

fn cycle_timeout(cur: u64, forward: bool) -> u64 {
    let order = [30_000_u64, 60_000, 120_000, 240_000];
    let idx = order.iter().position(|&t| t == cur).unwrap_or(2);
    let next = if forward {
        (idx + 1) % order.len()
    } else {
        (idx + order.len() - 1) % order.len()
    };
    order[next]
}

fn cycle_retries(cur: usize, forward: bool) -> usize {
    let order = [0_usize, 1, 2, 3, 5];
    let idx = order.iter().position(|&r| r == cur).unwrap_or(2);
    let next = if forward {
        (idx + 1) % order.len()
    } else {
        (idx + order.len() - 1) % order.len()
    };
    order[next]
}

fn save_tui_config(state: &mut TuiState) {
    if let Some(path) = state.session.config_path.clone()
        && let Err(err) = seadive_core::save_config(&path, &state.session.active_config)
    {
        state
            .session
            .push_log(format!("Failed saving config.toml: {err}"));
    }
}

pub(crate) fn open_onboarding_modal(state: &mut TuiState) {
    if state.session.is_busy() || state.session.recording.is_some() {
        state
            .session
            .push_log("Finish or stop the current task/recording before opening setup.");
        return;
    }
    state.refresh_icon_status();
    let summaries = build_provider_summaries_at(
        &state.session.active_config,
        &state.session.env_keys,
        state.session.config_path.as_deref(),
    );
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
    let summaries = build_provider_summaries_at(
        &state.session.active_config,
        &state.session.env_keys,
        state.session.config_path.as_deref(),
    );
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
        ProviderModalView::Settings { mut selected } => {
            selected = selected.min(SETTINGS_ROW_COUNT - 1);
            match code {
                KeyCode::Esc => {
                    return;
                }
                KeyCode::Up => {
                    selected = selected.saturating_sub(1);
                }
                KeyCode::Down => {
                    if selected + 1 < SETTINGS_ROW_COUNT {
                        selected += 1;
                    }
                }
                KeyCode::Left | KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ') => {
                    let forward = !matches!(code, KeyCode::Left);
                    let is_activate = matches!(code, KeyCode::Enter | KeyCode::Char(' '));
                    match selected {
                        0 => {
                            let next = if forward {
                                state.session.approval_mode.cycle()
                            } else {
                                state.session.approval_mode.cycle().cycle().cycle()
                            };
                            state.session.set_approval_mode(next);
                        }
                        1 => {
                            let opts = supported_thinking_modes(
                                &state.session.active_config.intelligence.base_url,
                                &state.session.active_config.intelligence.model,
                            );
                            if opts.len() > 1 {
                                let cur = state.session.active_config.intelligence.thinking_mode;
                                let idx = opts.iter().position(|&m| m == cur).unwrap_or(0);
                                let next = if forward {
                                    (idx + 1) % opts.len()
                                } else {
                                    (idx + opts.len() - 1) % opts.len()
                                };
                                state.session.set_thinking_mode(rt, opts[next]);
                            }
                        }
                        2 => {
                            let _ = state.session.toggle_vision();
                        }
                        3 => {
                            state.session.som_enabled = !state.session.som_enabled;
                        }
                        4 => {
                            let cur = state.session.active_config.intelligence.timeout_ms;
                            state.session.active_config.intelligence.timeout_ms =
                                cycle_timeout(cur, forward);
                            save_tui_config(state);
                            state.session.rebuild_shared_provider(Some(rt));
                        }
                        5 => {
                            let cur = state.session.active_config.intelligence.max_retries;
                            state.session.active_config.intelligence.max_retries =
                                cycle_retries(cur, forward);
                            save_tui_config(state);
                            state.session.rebuild_shared_provider(Some(rt));
                        }
                        6 => {
                            let cur = state.session.active_config.logging.level;
                            state.session.active_config.logging.level =
                                cycle_log_level(cur, forward);
                            save_tui_config(state);
                        }
                        7 if is_activate => {
                            prepare_moonshine_model(rt, &mut state.session, ev_tx.clone());
                        }
                        9 if is_activate => {
                            spawn_icon_detect_download(rt, state);
                        }
                        10 => {
                            let next = !state.session.active_config.preferences.auto_check_updates;
                            state.session.set_auto_check_updates(next);
                        }
                        11 if is_activate => {
                            if !state.update_checking
                                && !state.update_installing
                                && let Some(tx) = state.update_tx.clone()
                            {
                                if let Some(rel) = state
                                    .update_available
                                    .clone()
                                    .filter(|r| r.update_available)
                                    && state.update_ready_version.is_none()
                                {
                                    state.update_installing = true;
                                    state.update_status_msg = Some(format!(
                                        "Downloading & verifying v{}...",
                                        rel.latest_version
                                    ));
                                    rt.spawn(async move {
                                        let res = install_release_update(
                                            &rel,
                                            false,
                                            &seadive_runtime::CancelToken::new(),
                                        )
                                        .await;
                                        let _ = tx.send(TuiUpdateEvent::Installed(res));
                                    });
                                } else {
                                    state.update_checking = true;
                                    state.update_status_msg =
                                        Some("Checking GitHub Releases...".to_string());
                                    let ver = state.session.version.clone();
                                    rt.spawn(async move {
                                        let res = check_latest_release(
                                            &ver,
                                            &seadive_runtime::CancelToken::new(),
                                        )
                                        .await;
                                        let _ = tx.send(TuiUpdateEvent::Checked(res));
                                    });
                                }
                            }
                        }
                        12 if is_activate => {
                            open_provider_modal(state);
                            return;
                        }
                        13 if is_activate => {
                            let target = ProviderTarget {
                                id: state
                                    .session
                                    .active_config
                                    .intelligence
                                    .preset
                                    .clone()
                                    .unwrap_or_else(|| state.session.provider_label.clone()),
                                name: state.session.provider_label.clone(),
                                base_url: state.session.base_url.clone(),
                                credential_target: state
                                    .session
                                    .active_config
                                    .intelligence
                                    .credential_target
                                    .clone(),
                                auth_optional: state.session.auth_optional,
                            };
                            open_manage_keys_modal(state, target, false, false, None);
                            return;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
            state.provider_modal = Some(ProviderModalView::Settings { selected });
        }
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
                    let item = summaries[selected].clone();
                    open_manage_keys_modal(
                        state,
                        ProviderTarget {
                            id: item.id,
                            name: item.name,
                            base_url: item.base_url,
                            credential_target: item.credential_target,
                            auth_optional: item.auth_optional,
                        },
                        false,
                        false,
                        None,
                    );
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
                                summaries = build_provider_summaries_at(
                                    &state.session.active_config,
                                    &state.session.env_keys,
                                    state.session.config_path.as_deref(),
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
                        open_manage_keys_modal(
                            state,
                            ProviderTarget {
                                id: item.id,
                                name: item.name,
                                base_url: item.base_url,
                                credential_target: item.credential_target,
                                auth_optional: item.auth_optional,
                            },
                            true,
                            true,
                            None,
                        );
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
        ProviderModalView::ManageKeys {
            provider_id,
            provider_name,
            base_url,
            credential_target,
            auth_optional,
            mut keys,
            mut selected,
            sub_mode,
            open_models_after,
            mut error,
        } => {
            let mut next_sub = sub_mode;
            let mut keep_open = true;
            match next_sub {
                KeyManagerSubMode::Add {
                    mut name,
                    mut secret,
                    mut active_field,
                } => match code {
                    KeyCode::Esc => {
                        if keys.is_empty() {
                            open_provider_modal(state);
                            return;
                        }
                        error = None;
                        next_sub = KeyManagerSubMode::List;
                    }
                    KeyCode::Tab | KeyCode::Down | KeyCode::BackTab | KeyCode::Up => {
                        active_field = (active_field + 1) % 2;
                        error = None;
                        next_sub = KeyManagerSubMode::Add {
                            name,
                            secret,
                            active_field,
                        };
                    }
                    KeyCode::Backspace => {
                        if active_field == 0 {
                            name.pop();
                        } else {
                            secret.pop();
                        }
                        error = None;
                        next_sub = KeyManagerSubMode::Add {
                            name,
                            secret,
                            active_field,
                        };
                    }
                    KeyCode::Char(c) if is_text_char(modifiers) => {
                        if active_field == 0 {
                            name.push(c);
                        } else {
                            secret.push(c);
                        }
                        error = None;
                        next_sub = KeyManagerSubMode::Add {
                            name,
                            secret,
                            active_field,
                        };
                    }
                    KeyCode::Enter => {
                        if active_field == 0 && secret.trim().is_empty() {
                            next_sub = KeyManagerSubMode::Add {
                                name,
                                secret,
                                active_field: 1,
                            };
                        } else {
                            let label_opt = (!name.trim().is_empty()).then_some(name.as_str());
                            match state.session.add_api_key(
                                rt,
                                &credential_target,
                                label_opt,
                                &secret,
                            ) {
                                Ok(_meta) => {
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
                                        return;
                                    }
                                    keys = load_provider_keys_for_state(state, &credential_target);
                                    selected = keys.len().saturating_sub(1);
                                    error = None;
                                    next_sub = KeyManagerSubMode::List;
                                }
                                Err(err) => {
                                    error = Some(err.to_string());
                                    next_sub = KeyManagerSubMode::Add {
                                        name,
                                        secret,
                                        active_field,
                                    };
                                }
                            }
                        }
                    }
                    _ => {
                        next_sub = KeyManagerSubMode::Add {
                            name,
                            secret,
                            active_field,
                        };
                    }
                },
                KeyManagerSubMode::Rename { key_id, mut input } => match code {
                    KeyCode::Esc => {
                        error = None;
                        next_sub = KeyManagerSubMode::List;
                    }
                    KeyCode::Backspace => {
                        input.pop();
                        error = None;
                        next_sub = KeyManagerSubMode::Rename { key_id, input };
                    }
                    KeyCode::Char(c) if is_text_char(modifiers) => {
                        input.push(c);
                        error = None;
                        next_sub = KeyManagerSubMode::Rename { key_id, input };
                    }
                    KeyCode::Enter => {
                        match state
                            .session
                            .rename_api_key(&credential_target, key_id, &input)
                        {
                            Ok(()) => {
                                keys = load_provider_keys_for_state(state, &credential_target);
                                error = None;
                                next_sub = KeyManagerSubMode::List;
                            }
                            Err(err) => {
                                error = Some(err.to_string());
                                next_sub = KeyManagerSubMode::Rename { key_id, input };
                            }
                        }
                    }
                    _ => {
                        next_sub = KeyManagerSubMode::Rename { key_id, input };
                    }
                },
                KeyManagerSubMode::ConfirmDelete { key_id } => match code {
                    KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                        match state.session.delete_api_key(rt, &credential_target, key_id) {
                            Ok(()) => {
                                keys = load_provider_keys_for_state(state, &credential_target);
                                selected = selected.min(keys.len());
                                error = None;
                            }
                            Err(err) => {
                                error = Some(err.to_string());
                            }
                        }
                        next_sub = KeyManagerSubMode::List;
                    }
                    KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                        error = None;
                        next_sub = KeyManagerSubMode::List;
                    }
                    _ => {
                        next_sub = KeyManagerSubMode::ConfirmDelete { key_id };
                    }
                },
                KeyManagerSubMode::List => {
                    let total_rows = keys.len() + 1;
                    selected = selected.min(total_rows.saturating_sub(1));
                    let on_key = selected < keys.len();
                    let shift = modifiers.contains(KeyModifiers::SHIFT);
                    match code {
                        KeyCode::Esc => {
                            keep_open = false;
                        }
                        KeyCode::Up if shift && on_key => {
                            let key_id = keys[selected].id;
                            match state
                                .session
                                .move_api_key(rt, &credential_target, key_id, -1)
                            {
                                Ok(()) => {
                                    keys = load_provider_keys_for_state(state, &credential_target);
                                    selected = selected.saturating_sub(1);
                                    error = None;
                                }
                                Err(err) => error = Some(err.to_string()),
                            }
                            next_sub = KeyManagerSubMode::List;
                        }
                        KeyCode::Down if shift && on_key => {
                            let key_id = keys[selected].id;
                            match state
                                .session
                                .move_api_key(rt, &credential_target, key_id, 1)
                            {
                                Ok(()) => {
                                    keys = load_provider_keys_for_state(state, &credential_target);
                                    if selected + 1 < keys.len() {
                                        selected += 1;
                                    }
                                    error = None;
                                }
                                Err(err) => error = Some(err.to_string()),
                            }
                            next_sub = KeyManagerSubMode::List;
                        }
                        KeyCode::Up => {
                            selected = selected.saturating_sub(1);
                            error = None;
                            next_sub = KeyManagerSubMode::List;
                        }
                        KeyCode::Down => {
                            if selected + 1 < total_rows {
                                selected += 1;
                            }
                            error = None;
                            next_sub = KeyManagerSubMode::List;
                        }
                        KeyCode::Char('a' | 'A' | '+') if is_text_char(modifiers) => {
                            error = None;
                            next_sub = KeyManagerSubMode::Add {
                                name: String::new(),
                                secret: String::new(),
                                active_field: 0,
                            };
                        }
                        KeyCode::Enter if !on_key => {
                            error = None;
                            next_sub = KeyManagerSubMode::Add {
                                name: String::new(),
                                secret: String::new(),
                                active_field: 0,
                            };
                        }
                        KeyCode::Char(' ') | KeyCode::Char('e' | 'E')
                            if on_key
                                && (code == KeyCode::Char(' ') || is_text_char(modifiers)) =>
                        {
                            let item = &keys[selected];
                            let next_enabled = !item.enabled;
                            match state.session.set_api_key_enabled(
                                rt,
                                &credential_target,
                                item.id,
                                next_enabled,
                            ) {
                                Ok(()) => {
                                    keys = load_provider_keys_for_state(state, &credential_target);
                                    error = None;
                                }
                                Err(KeyStoreError::LastEnabledKey) => {
                                    error = Some(
                                        "At least one API key must remain enabled for this provider."
                                            .to_string(),
                                    );
                                }
                                Err(err) => error = Some(err.to_string()),
                            }
                            next_sub = KeyManagerSubMode::List;
                        }
                        KeyCode::Char('u' | 'U') if on_key && is_text_char(modifiers) => {
                            let key_id = keys[selected].id;
                            match state
                                .session
                                .move_api_key(rt, &credential_target, key_id, -1)
                            {
                                Ok(()) => {
                                    keys = load_provider_keys_for_state(state, &credential_target);
                                    selected = selected.saturating_sub(1);
                                    error = None;
                                }
                                Err(err) => error = Some(err.to_string()),
                            }
                            next_sub = KeyManagerSubMode::List;
                        }
                        KeyCode::Char('j' | 'J') if on_key && is_text_char(modifiers) => {
                            let key_id = keys[selected].id;
                            match state
                                .session
                                .move_api_key(rt, &credential_target, key_id, 1)
                            {
                                Ok(()) => {
                                    keys = load_provider_keys_for_state(state, &credential_target);
                                    if selected + 1 < keys.len() {
                                        selected += 1;
                                    }
                                    error = None;
                                }
                                Err(err) => error = Some(err.to_string()),
                            }
                            next_sub = KeyManagerSubMode::List;
                        }
                        KeyCode::Char('r' | 'R') if on_key && is_text_char(modifiers) => {
                            let item = &keys[selected];
                            error = None;
                            next_sub = KeyManagerSubMode::Rename {
                                key_id: item.id,
                                input: item.name.clone(),
                            };
                        }
                        KeyCode::Char('d' | 'D') | KeyCode::Delete
                            if on_key && (code == KeyCode::Delete || is_text_char(modifiers)) =>
                        {
                            error = None;
                            next_sub = KeyManagerSubMode::ConfirmDelete {
                                key_id: keys[selected].id,
                            };
                        }
                        _ => {
                            next_sub = KeyManagerSubMode::List;
                        }
                    }
                }
            }
            if !keep_open {
                open_provider_modal(state);
            } else {
                state.provider_modal = Some(ProviderModalView::ManageKeys {
                    provider_id,
                    provider_name,
                    base_url,
                    credential_target,
                    auth_optional,
                    keys,
                    selected,
                    sub_mode: next_sub,
                    open_models_after,
                    error,
                });
            }
        }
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
                        let keys_path = resolve_keys_path(state.session.config_path.as_deref());
                        let has_key = !resolve_keys_for_provider_at(
                            keys_path.as_deref(),
                            &state.session.env_keys,
                            &target.base_url,
                            Some(&target.id),
                            &target.credential_target,
                        )
                        .is_empty();
                        if !has_key && !target.auth_optional {
                            open_manage_keys_modal(
                                state,
                                target,
                                true,
                                true,
                                Some(
                                    "Remote endpoint requires an API key (saved profile; enter key now)."
                                        .to_string(),
                                ),
                            );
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
                        state.session.set_approval_mode(modes[0]);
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
                        state.session.set_approval_mode(modes[1]);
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
                        state.session.set_approval_mode(modes[2]);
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
                        state.session.set_approval_mode(modes[3]);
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
                    let nav_count = field_count + 2;
                    active_field %= nav_count;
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
                            active_field = (active_field + 1) % nav_count;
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
                            active_field = (active_field + nav_count - 1) % nav_count;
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
                        KeyCode::Backspace if active_field < field_count => {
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
                        KeyCode::Char(' ') if active_field >= field_count => {
                            if active_field == field_count {
                                prepare_moonshine_model(rt, &mut state.session, ev_tx.clone());
                            } else {
                                spawn_icon_detect_download(rt, state);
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
                                error,
                            });
                        }
                        KeyCode::Char(c)
                            if is_text_char(modifiers) && active_field < field_count =>
                        {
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
                        KeyCode::Enter if active_field >= field_count => {
                            if active_field == field_count {
                                prepare_moonshine_model(rt, &mut state.session, ev_tx.clone());
                            } else {
                                spawn_icon_detect_download(rt, state);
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
                                error,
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
        ProviderModalView::Settings { selected } => {
            let thinking_opts = supported_thinking_modes(
                &state.session.active_config.intelligence.base_url,
                &state.session.active_config.intelligence.model,
            );
            let thinking_val = if thinking_opts.len() <= 1 {
                "Standard (non-thinking)".to_string()
            } else {
                state
                    .session
                    .active_config
                    .intelligence
                    .thinking_mode
                    .label()
                    .to_string()
            };
            let stt_val = if state.session.downloading_stt {
                "Downloading..."
            } else if state.session.local_stt.is_some() {
                "Loaded (Enter to refresh)"
            } else if state.session.stt_ready {
                "Installed (Enter to preload)"
            } else {
                "Missing (Enter to download)"
            };
            let upd_val = if let Some(ver) = &state.update_ready_version {
                format!("v{ver} installed — restart Seadive")
            } else if state.update_installing {
                "Downloading & verifying...".to_string()
            } else if state.update_checking {
                "Checking GitHub Releases...".to_string()
            } else if let Some(rel) = state
                .update_available
                .as_ref()
                .filter(|r| r.update_available)
            {
                format!("v{} available (Enter to install)", rel.latest_version)
            } else {
                "Enter to check GitHub Releases".to_string()
            };
            let rows: Vec<(&str, String)> = vec![
                (
                    "Approval Mode",
                    state.session.approval_mode.label().to_string(),
                ),
                ("Thinking Mode", thinking_val),
                (
                    "Vision Capture (F4)",
                    if state.session.vision_enabled {
                        "On"
                    } else {
                        "Off"
                    }
                    .to_string(),
                ),
                (
                    "Set-of-Marks Grounding",
                    if state.session.som_enabled {
                        "On"
                    } else {
                        "Off"
                    }
                    .to_string(),
                ),
                (
                    "Request Timeout",
                    format!(
                        "{} s",
                        state.session.active_config.intelligence.timeout_ms / 1000
                    ),
                ),
                (
                    "Max Retries",
                    state
                        .session
                        .active_config
                        .intelligence
                        .max_retries
                        .to_string(),
                ),
                (
                    "Log Level",
                    state
                        .session
                        .active_config
                        .logging
                        .level
                        .as_str()
                        .to_string(),
                ),
                ("Moonshine STT (CPU)", stt_val.to_string()),
                ("Windows OCR", "Built-in (no download)".to_string()),
                (
                    "Icon Detection ONNX",
                    if state.icon_downloading {
                        "Downloading..."
                    } else if state.icon_detect_installed {
                        "Installed"
                    } else {
                        "Missing (Enter to download ~3 MiB)"
                    }
                    .to_string(),
                ),
                (
                    "Auto-check Updates",
                    if state.session.active_config.preferences.auto_check_updates {
                        "On"
                    } else {
                        "Off"
                    }
                    .to_string(),
                ),
                ("Updates", upd_val),
                (
                    "Providers & Models",
                    format!(
                        "{} · {} (Enter)",
                        state.session.provider_label, state.session.model
                    ),
                ),
                ("Active API Keys", {
                    let active_keys = load_provider_keys_for_state(
                        state,
                        &state.session.active_config.intelligence.credential_target,
                    );
                    if active_keys.is_empty() {
                        if state.session.auth_optional {
                            "Local/Optional (Enter to manage)".to_string()
                        } else {
                            "No Key (Enter to add)".to_string()
                        }
                    } else {
                        let on = active_keys.iter().filter(|k| k.enabled).count();
                        format!("{on}/{} enabled (Enter to manage)", active_keys.len())
                    }
                }),
            ];
            let inner = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(5), Constraint::Length(3)])
                .margin(1)
                .split(popup);
            f.render_widget(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::Cyan))
                    .title(format!(
                        "Settings [F3] — Seadive v{}",
                        state.session.version
                    )),
                popup,
            );
            let items: Vec<ListItem<'_>> = rows
                .iter()
                .enumerate()
                .map(|(i, (k, v))| {
                    let style = if i == *selected {
                        Style::default()
                            .fg(Color::Black)
                            .bg(Color::Cyan)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(Color::White)
                    };
                    ListItem::new(Line::from(Span::styled(format!(" {k:<24} {v}"), style)))
                })
                .collect();
            f.render_widget(List::new(items), inner[0]);
            let status_line = match *selected {
                7 => "Required for voice commands.",
                8 => "Reads on-screen text with no download needed.",
                9 => state
                    .icon_status_msg
                    .as_deref()
                    .unwrap_or("Recommended for smoother operations."),
                _ => state
                    .update_status_msg
                    .as_deref()
                    .unwrap_or("Saved automatically to config.toml."),
            };
            let footer = Paragraph::new(vec![
                Line::from(status_line),
                Line::from(Span::styled(
                    "[Up/Down] Select  [Left/Right/Enter] Change/Run  [Esc] Close",
                    Style::default().fg(Color::Green),
                )),
            ])
            .style(Style::default().fg(Color::DarkGray));
            f.render_widget(footer, inner[1]);
        }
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
                    let key_tag = if !s.keys.is_empty() {
                        format!("{}/{} Keys", s.enabled_key_count, s.keys.len())
                    } else if s.credential_present {
                        "Key OK".to_string()
                    } else if s.auth_optional {
                        "Local/Opt".to_string()
                    } else {
                        "No Key".to_string()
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
                "[Up/Down] Select | [Enter] Models | [K] Manage Keys | [A] Add Custom | [D] Remove Custom | [Esc] Close",
            );
            f.render_widget(
                Paragraph::new(footer_text)
                    .style(Style::default().fg(Color::DarkGray))
                    .wrap(Wrap { trim: true }),
                inner[1],
            );
        }
        ProviderModalView::ManageKeys {
            provider_name,
            credential_target,
            keys,
            selected,
            sub_mode,
            error,
            ..
        } => {
            let block = Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow))
                .title(format!("API Keys — {provider_name} (keys.dpapi)"));
            match sub_mode {
                KeyManagerSubMode::Add {
                    name,
                    secret,
                    active_field,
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
                    let masked = "*".repeat(secret.chars().count());
                    let mut lines = vec![
                        Line::from(format!(
                            "Stored encrypted in shared keys.dpapi (`{credential_target}`)"
                        )),
                        Line::from(
                            "Never read from environment variables or Windows Credential Manager.",
                        ),
                        Line::from(""),
                        Line::from(Span::styled(
                            format!(
                                "{} Label (opt): {}",
                                if *active_field == 0 { ">" } else { " " },
                                name
                            ),
                            f_style(0),
                        )),
                        Line::from(Span::styled(
                            format!(
                                "{} API Key:     {masked}_",
                                if *active_field == 1 { ">" } else { " " }
                            ),
                            f_style(1),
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
                        "[Tab/Up/Down] Switch Field   [Enter] Add Key   [Esc] Back",
                        Style::default().fg(Color::Green),
                    )));
                    f.render_widget(
                        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
                        popup,
                    );
                }
                KeyManagerSubMode::Rename { key_id, input } => {
                    let mut lines = vec![
                        Line::from(format!("Rename API key #{key_id} for {provider_name}")),
                        Line::from(""),
                        Line::from(Span::styled(
                            format!("New Label: {input}_"),
                            Style::default()
                                .fg(Color::Yellow)
                                .add_modifier(Modifier::BOLD),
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
                        "[Enter] Save Name   [Esc] Cancel",
                        Style::default().fg(Color::Green),
                    )));
                    f.render_widget(
                        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
                        popup,
                    );
                }
                KeyManagerSubMode::ConfirmDelete { key_id } => {
                    let key_desc = keys.iter().find(|k| k.id == *key_id).map_or_else(
                        || format!("#{key_id}"),
                        |k| format!("{} ({})", k.name, k.masked),
                    );
                    let lines = vec![
                        Line::from(Span::styled(
                            format!("Delete API key `{key_desc}` from {provider_name}?"),
                            Style::default()
                                .fg(Color::LightRed)
                                .add_modifier(Modifier::BOLD),
                        )),
                        Line::from(""),
                        Line::from(
                            "This removes the key from the shared GUI & CLI keys.dpapi store.",
                        ),
                        Line::from(""),
                        Line::from(Span::styled(
                            "[Y / Enter] Delete   [N / Esc] Cancel",
                            Style::default().fg(Color::Yellow),
                        )),
                    ];
                    f.render_widget(
                        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
                        popup,
                    );
                }
                KeyManagerSubMode::List => {
                    let inner = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([Constraint::Min(4), Constraint::Length(3)])
                        .margin(1)
                        .split(popup);
                    f.render_widget(block, popup);

                    let total_rows = keys.len() + 1;
                    let sel = (*selected).min(total_rows.saturating_sub(1));
                    let visible_rows = inner[0].height as usize;
                    let offset = sel.saturating_sub(visible_rows.saturating_sub(1));
                    let mut items: Vec<ListItem<'_>> = keys
                        .iter()
                        .enumerate()
                        .skip(offset)
                        .take(visible_rows)
                        .map(|(i, k)| {
                            let st = if k.enabled { "ON " } else { "OFF" };
                            let text = format!(" #{} [{}] {:<18} {}", i + 1, st, k.name, k.masked);
                            let style = if i == sel {
                                Style::default()
                                    .fg(Color::Black)
                                    .bg(Color::Cyan)
                                    .add_modifier(Modifier::BOLD)
                            } else if k.enabled {
                                Style::default().fg(Color::White)
                            } else {
                                Style::default().fg(Color::DarkGray)
                            };
                            ListItem::new(Line::from(Span::styled(text, style)))
                        })
                        .collect();

                    if items.len() < visible_rows && offset <= keys.len() {
                        let add_style = if sel == keys.len() {
                            Style::default()
                                .fg(Color::Black)
                                .bg(Color::Yellow)
                                .add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(Color::Yellow)
                        };
                        items.push(ListItem::new(Line::from(Span::styled(
                            " + Add API Key (append to failover order)...",
                            add_style,
                        ))));
                    }

                    f.render_widget(List::new(items), inner[0]);
                    let status_line = error.as_deref().unwrap_or(
                        "Enabled keys are tried from #1 downward on quota/auth errors (shared with GUI).",
                    );
                    let status_color = if error.is_some() {
                        Color::LightRed
                    } else {
                        Color::DarkGray
                    };
                    f.render_widget(
                        Paragraph::new(vec![
                            Line::from(Span::styled(status_line, Style::default().fg(status_color))),
                            Line::from(Span::styled(
                                "[Space/E] Toggle | [U/Shift+Up] Up | [J/Shift+Dn] Down | [R] Rename | [A] Add | [D] Delete | [Esc] Back",
                                Style::default().fg(Color::Green),
                            )),
                        ])
                        .wrap(Wrap { trim: true }),
                        inner[1],
                    );
                }
            }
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
                            "Your keys stay encrypted in keys.dpapi (Windows DPAPI), never in config.toml or env vars.",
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
                            "Stored encrypted in shared keys.dpapi (Windows DPAPI)."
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
                    let field_count = if is_custom { 4 } else { 2 };
                    let stt_status = if state.session.downloading_stt {
                        "Downloading..."
                    } else if state.session.stt_ready {
                        "Installed"
                    } else {
                        "Enter to download ~257 MiB"
                    };
                    let icon_status = if state.icon_downloading {
                        "Downloading..."
                    } else if state.icon_detect_installed {
                        "Installed"
                    } else {
                        "Enter to download ~3 MiB"
                    };
                    lines.push(Line::from(""));
                    lines.push(Line::from(Span::styled(
                        "Local Components:",
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    )));
                    lines.push(Line::from(Span::styled(
                        "  Windows OCR (built-in text grounding) [Built-in] — Reads on-screen text with no download needed.",
                        Style::default().fg(Color::Green),
                    )));
                    lines.push(Line::from(Span::styled(
                        format!(
                            "{} Moonshine Medium STT (offline CPU voice) [{stt_status}] — Required for voice commands.",
                            if *active_field == field_count { ">" } else { " " }
                        ),
                        f_style(field_count),
                    )));
                    lines.push(Line::from(Span::styled(
                        format!(
                            "{} Icon Detection ONNX (Set-of-Marks) [{icon_status}] — Recommended for smoother operations.",
                            if *active_field == field_count + 1 { ">" } else { " " }
                        ),
                        f_style(field_count + 1),
                    )));
                    if let Some(msg) = &state.icon_status_msg {
                        lines.push(Line::from(Span::styled(
                            msg.as_str(),
                            Style::default().fg(Color::DarkGray),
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
                        "[Tab/Up/Down] Navigate   [Enter] Save / Download   [Esc] Back",
                        Style::default().fg(Color::Green),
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
