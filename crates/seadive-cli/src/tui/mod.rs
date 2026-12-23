use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use anyhow::Context;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use seadive_core::AppConfig;
use seadive_intelligence::ListedModel;
use seadive_safety::ApprovalMode;
pub use seadive_session::{
    HandsFreeRuntime, PendingApproval, SessionEvent as UiEvent, SessionState,
};
use seadive_session::{
    ReleaseCheckResult, UpdateInstallReport, build_vision_status_report, check_latest_release,
    recall_history_next, recall_history_prev, record_command_history, toggle_hands_free_mode,
    toggle_voice_capture,
};

use modal::{
    handle_provider_modal_key, open_onboarding_modal, open_provider_modal, open_settings_modal,
};
use render::draw_frame;
#[cfg(test)]
use render::wrap_text;

mod modal;
mod render;
#[cfg(test)]
mod tests;

pub enum TuiUpdateEvent {
    Checked(Result<ReleaseCheckResult, String>),
    Installed(Result<UpdateInstallReport, String>),
    IconDetectFinished(Result<PathBuf, String>),
}

/// Sub-state inside the TUI multi-key manager modal (matches GUI key management).
pub enum KeyManagerSubMode {
    List,
    Add {
        name: String,
        secret: String,
        active_field: usize,
    },
    Rename {
        key_id: u64,
        input: String,
    },
    ConfirmDelete {
        key_id: u64,
    },
}

/// Interactive `[F9]`/`[F3]` modal state for providers, multi-key store, onboarding, and settings.
pub enum ProviderModalView {
    Settings {
        selected: usize,
    },
    Providers {
        selected: usize,
        status_msg: Option<String>,
        summaries: Vec<crate::ProviderSummary>,
    },
    Models {
        provider_id: String,
        provider_name: String,
        base_url: String,
        credential_target: String,
        auth_optional: bool,
        loading: bool,
        error: Option<String>,
        models: Vec<ListedModel>,
        filter: String,
        selected: usize,
        manual_mode: bool,
        manual_model: String,
    },
    ManageKeys {
        provider_id: String,
        provider_name: String,
        base_url: String,
        credential_target: String,
        auth_optional: bool,
        keys: Vec<seadive_session::ProviderKeyMeta>,
        selected: usize,
        sub_mode: KeyManagerSubMode,
        open_models_after: bool,
        error: Option<String>,
    },
    CustomForm {
        name: String,
        base_url: String,
        api_key: String,
        active_field: usize,
        error: Option<String>,
    },
    Onboarding {
        step: usize,
        selected_provider: usize,
        summaries: Vec<crate::ProviderSummary>,
        custom_name: String,
        custom_base_url: String,
        api_key: String,
        model_id: String,
        active_field: usize,
        error: Option<String>,
    },
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let mut stdout = std::io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen);
    }
}

/// Thin Ratatui wrapper around shared UI-agnostic [`SessionState`].
pub struct TuiState {
    pub session: SessionState,
    pub provider_modal: Option<ProviderModalView>,
    steering_paused: bool,
    pub update_tx: Option<Sender<TuiUpdateEvent>>,
    pub update_checking: bool,
    pub update_installing: bool,
    pub update_available: Option<ReleaseCheckResult>,
    pub update_ready_version: Option<String>,
    pub update_status_msg: Option<String>,
    pub icon_downloading: bool,
    pub icon_detect_installed: bool,
    pub icon_status_msg: Option<String>,
}

impl std::ops::Deref for TuiState {
    type Target = SessionState;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl std::ops::DerefMut for TuiState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.session
    }
}

impl TuiState {
    /// Initializes interactive TUI state backed by [`SessionState`] with resolved runtime env.
    #[must_use]
    pub fn new_with_runtime_env(
        config: &AppConfig,
        config_path: Option<PathBuf>,
        env_keys: HashMap<String, String>,
        cdp_port: u16,
        max_turns: usize,
        vision: bool,
        approval_mode: ApprovalMode,
    ) -> Self {
        Self {
            session: SessionState::new_with_runtime_env(
                config,
                config_path,
                env_keys,
                cdp_port,
                max_turns,
                vision,
                approval_mode,
            ),
            provider_modal: None,
            steering_paused: false,
            update_tx: None,
            update_checking: false,
            update_installing: false,
            update_available: None,
            update_ready_version: None,
            update_status_msg: None,
            icon_downloading: false,
            icon_detect_installed: build_vision_status_report(config).icon_detect_installed,
            icon_status_msg: None,
        }
    }

    /// Initializes interactive TUI state backed by [`SessionState`].
    #[must_use]
    pub fn new(
        config: &AppConfig,
        env_api_key: Option<&str>,
        cdp_port: u16,
        max_turns: usize,
        vision: bool,
        approval_mode: ApprovalMode,
    ) -> Self {
        Self {
            session: SessionState::new(
                config,
                env_api_key,
                cdp_port,
                max_turns,
                vision,
                approval_mode,
            ),
            provider_modal: None,
            steering_paused: false,
            update_tx: None,
            update_checking: false,
            update_installing: false,
            update_available: None,
            update_ready_version: None,
            update_status_msg: None,
            icon_downloading: false,
            icon_detect_installed: build_vision_status_report(config).icon_detect_installed,
            icon_status_msg: None,
        }
    }

    /// Refreshes whether `OmniParser-icon_detect` is installed on disk.
    pub fn refresh_icon_status(&mut self) {
        self.icon_detect_installed =
            build_vision_status_report(&self.session.active_config).icon_detect_installed;
    }

    /// Attaches resolved config save path and provider API-key environment overrides.
    #[must_use]
    pub fn with_runtime_env(
        mut self,
        config_path: Option<PathBuf>,
        env_keys: HashMap<String, String>,
    ) -> Self {
        self.session = self.session.with_runtime_env(config_path, env_keys);
        self
    }

    /// Applies an incoming [`UiEvent`], updating the `[F9]` modal when model discovery finishes.
    pub fn apply_event(&mut self, ev: UiEvent) -> Option<String> {
        if let UiEvent::ProviderModelsLoaded { request_id, models } = ev {
            if request_id == self.session.provider_fetch_seq
                && let Some(ProviderModalView::Models {
                    loading,
                    error,
                    models: dst_models,
                    selected,
                    manual_mode,
                    ..
                }) = self.provider_modal.as_mut()
            {
                *loading = false;
                match models {
                    Ok(list) => {
                        *error = if list.is_empty() {
                            Some(
                                "Endpoint returned 0 listed models; press [Tab] to type a model ID manually."
                                    .to_string(),
                            )
                        } else {
                            None
                        };
                        *manual_mode = list.is_empty();
                        *dst_models = list;
                        *selected = 0;
                    }
                    Err(err) => {
                        *error = Some(format!(
                            "{err} (Press [Tab] to type a model ID manually or [F5] to retry)"
                        ));
                    }
                }
            }
            return None;
        }
        if matches!(ev, UiEvent::TaskFinished { .. }) {
            self.steering_paused = false;
        }
        self.session.apply_event(ev)
    }
}

/// Runs the interactive live Ratatui + Crossterm application (`SPEC.md` §13).
#[allow(clippy::too_many_arguments)]
pub fn run_interactive_ui(
    config: &AppConfig,
    config_path: Option<PathBuf>,
    env_keys: HashMap<String, String>,
    vision: bool,
    som_enabled: bool,
    hands_free: bool,
    cdp_port: u16,
    max_turns: usize,
    approval_mode: ApprovalMode,
    open_setup_if_unconfigured: bool,
) -> anyhow::Result<()> {
    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .context("failed to build interactive async runtime")?,
    );

    enable_raw_mode().context("failed to enable terminal raw mode")?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen).context("failed to switch terminal screen")?;
    let _guard = TerminalGuard;

    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend).context("failed to initialize Ratatui terminal")?;

    let mut state = TuiState::new_with_runtime_env(
        config,
        config_path,
        env_keys,
        cdp_port,
        max_turns,
        vision,
        approval_mode,
    );
    state.session.som_enabled = som_enabled;
    state.session.refresh_system_metrics();

    if open_setup_if_unconfigured
        && !state.session.credential_present
        && !state.session.auth_optional
    {
        open_onboarding_modal(&mut state);
    }

    let (ev_tx, ev_rx) = mpsc::channel::<UiEvent>();
    let (upd_tx, upd_rx) = mpsc::channel::<TuiUpdateEvent>();
    state.update_tx = Some(upd_tx.clone());
    if state.session.active_config.preferences.auto_check_updates {
        state.update_checking = true;
        let ver = state.session.version.clone();
        let tx = upd_tx;
        rt.spawn(async move {
            let res = check_latest_release(&ver, &seadive_runtime::CancelToken::new()).await;
            let _ = tx.send(TuiUpdateEvent::Checked(res));
        });
    }
    state.session.spawn_warmup(&rt, ev_tx.clone(), hands_free);

    let mut last_metrics = Instant::now();
    let mut last_draw = Instant::now();
    let mut dirty = true;

    loop {
        while let Ok(upd) = upd_rx.try_recv() {
            dirty = true;
            match upd {
                TuiUpdateEvent::Checked(Ok(rel)) => {
                    state.update_checking = false;
                    if rel.update_available {
                        state.update_status_msg = Some(format!(
                            "Update v{} available (current v{}).",
                            rel.latest_version, rel.current_version
                        ));
                        state.session.push_log(format!(
                            "Update v{} available — press [F3] Settings to install.",
                            rel.latest_version
                        ));
                    } else {
                        state.update_status_msg =
                            Some(format!("Up to date (v{}).", rel.current_version));
                    }
                    state.update_available = Some(rel);
                }
                TuiUpdateEvent::Checked(Err(err)) => {
                    state.update_checking = false;
                    state.update_status_msg = Some(format!("Update check failed: {err}"));
                }
                TuiUpdateEvent::Installed(Ok(rep)) => {
                    state.update_installing = false;
                    state.update_ready_version = Some(rep.version.clone());
                    state.update_status_msg = Some(format!(
                        "Installed v{}! Restart Seadive to use it.",
                        rep.version
                    ));
                    state.session.push_log(format!(
                        "Updated CLI to v{} — restart to finish.",
                        rep.version
                    ));
                }
                TuiUpdateEvent::Installed(Err(err)) => {
                    state.update_installing = false;
                    state.update_status_msg = Some(format!("Update failed: {err}"));
                    state.session.push_log(format!("Update failed: {err}"));
                }
                TuiUpdateEvent::IconDetectFinished(Ok(path)) => {
                    state.icon_downloading = false;
                    state.icon_detect_installed = true;
                    state.icon_status_msg =
                        Some(format!("Installed icon_detect ONNX at {}", path.display()));
                    state.session.push_log(format!(
                        "Icon Detection ONNX installed at {}.",
                        path.display()
                    ));
                }
                TuiUpdateEvent::IconDetectFinished(Err(err)) => {
                    state.icon_downloading = false;
                    state.icon_status_msg = Some(format!("Download failed: {err}"));
                    state
                        .session
                        .push_log(format!("Icon Detection ONNX download failed: {err}"));
                }
            }
        }
        while let Ok(ev) = ev_rx.try_recv() {
            dirty = true;
            if let Some(spoken_cmd) = state.apply_event(ev) {
                record_command_history(&mut state.session, &spoken_cmd);
                state.session.start_task_execution(
                    &rt,
                    &spoken_cmd,
                    "interactive_ui",
                    ev_tx.clone(),
                );
            }
        }

        if last_metrics.elapsed() >= Duration::from_secs(2) {
            state.session.refresh_system_metrics();
            last_metrics = Instant::now();
            dirty = true;
        }
        if state.session.recording.is_some() && last_draw.elapsed() >= Duration::from_millis(100) {
            dirty = true;
        }

        if dirty {
            draw_frame(&mut terminal, &state)?;
            last_draw = Instant::now();
            dirty = false;
        }

        if event::poll(Duration::from_millis(40)).context("terminal event poll failed")?
            && let Event::Key(key) = event::read().context("terminal event read failed")?
        {
            if key.kind != KeyEventKind::Press {
                continue;
            }
            dirty = true;
            if handle_key_event(key.code, key.modifiers, &rt, &mut state, &ev_tx) {
                break;
            }
        }
    }

    state.session.shutdown();
    Ok(())
}

fn handle_key_event(
    code: KeyCode,
    modifiers: KeyModifiers,
    rt: &Arc<tokio::runtime::Runtime>,
    state: &mut TuiState,
    ev_tx: &Sender<UiEvent>,
) -> bool {
    if modifiers.contains(KeyModifiers::CONTROL) && matches!(code, KeyCode::Char('q' | 'Q')) {
        return true;
    }

    // Active authorization prompt captures Y/N/Esc first.
    if state.session.pending_approval.is_some() {
        match code {
            KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                let _ = state.session.respond_approval(true, "");
            }
            KeyCode::Char('n' | 'N') | KeyCode::Esc => {
                let _ = state
                    .session
                    .respond_approval(false, "denied by user in interactive UI");
            }
            _ => {}
        }
        return false;
    }

    if state.provider_modal.is_some() {
        handle_provider_modal_key(code, modifiers, rt, state, ev_tx);
        return false;
    }

    let is_plain_char =
        !modifiers.contains(KeyModifiers::CONTROL) && !modifiers.contains(KeyModifiers::ALT);

    match code {
        KeyCode::Esc if state.session.recording.is_none() => {
            if !state.session.input.is_empty() {
                state.session.input.clear();
                state.session.history_cursor = None;
                if state.steering_paused
                    && !state.session.hands_free_paused
                    && !state.session.voice_auto_paused
                    && state.session.resume_paused_task("Resumed paused task.")
                {
                    state.steering_paused = false;
                }
                return false;
            }
            if state.session.sticky_overlay_active {
                state.session.clear_overlay();
                state.session.push_log("Screen overlay cleared.");
                return false;
            }
            if !state.session.is_busy() {
                return true;
            }
        }
        KeyCode::F(1) => {
            open_onboarding_modal(state);
        }
        KeyCode::F(8) => {
            state.session.clear_overlay();
            state.session.push_log("Screen overlay cleared.");
        }
        KeyCode::F(9) => {
            open_provider_modal(state);
        }
        KeyCode::Char('p' | 'P') if modifiers.contains(KeyModifiers::CONTROL) => {
            open_provider_modal(state);
        }
        KeyCode::Up if !state.session.is_busy() && state.session.recording.is_none() => {
            recall_history_prev(&mut state.session);
        }
        KeyCode::Down if !state.session.is_busy() && state.session.recording.is_none() => {
            recall_history_next(&mut state.session);
        }
        KeyCode::F(5) => {
            state
                .session
                .cancel_active_task("Cancellation requested by user.");
            state.steering_paused = false;
        }
        KeyCode::F(4) => {
            let _ = state.session.toggle_vision();
        }
        KeyCode::F(6) => {
            let _ = state.session.cycle_approval_mode();
        }
        KeyCode::F(7) => {
            toggle_hands_free_mode(rt, &mut state.session, ev_tx.clone());
        }
        KeyCode::F(2) => {
            toggle_voice_capture(rt, &mut state.session, ev_tx.clone());
        }
        KeyCode::F(3) => {
            open_settings_modal(state);
        }
        KeyCode::Char('r' | 'R') if modifiers.contains(KeyModifiers::CONTROL) => {
            toggle_voice_capture(rt, &mut state.session, ev_tx.clone());
        }
        KeyCode::Enter => {
            if state.session.recording.is_some() {
                toggle_voice_capture(rt, &mut state.session, ev_tx.clone());
            } else if state.session.running_control.is_some() {
                let cmd = state.session.input.trim().to_string();
                state.session.input.clear();
                state.session.history_cursor = None;
                state.steering_paused = false;
                if !cmd.is_empty() {
                    record_command_history(&mut state.session, &cmd);
                    state.session.apply_mid_flight_steering(&cmd);
                } else if let Some(ctrl) = &state.session.running_control {
                    if ctrl.is_paused() {
                        state.session.resume_paused_task("Resumed paused task.");
                    } else if state.session.approval_mode == ApprovalMode::Guide {
                        ctrl.steer("next");
                        state.session.push_log("  [Guide] Advanced to next step.");
                    }
                }
            } else if !state.session.is_busy() {
                let cmd = state.session.input.trim().to_string();
                state.session.input.clear();
                state.session.history_cursor = None;
                if !cmd.is_empty() {
                    record_command_history(&mut state.session, &cmd);
                    state.session.push_log(format!("Command: \"{cmd}\""));
                    state
                        .session
                        .start_task_execution(rt, &cmd, "interactive_ui", ev_tx.clone());
                }
            }
        }
        KeyCode::Backspace => {
            if !state.session.input.is_empty() {
                if let Some(ctrl) = &state.session.running_control
                    && state.session.recording.is_none()
                {
                    if !ctrl.is_paused() {
                        ctrl.pause();
                        state.steering_paused = true;
                        state.session.stage = "PAUSED (STEERING)".to_string();
                    } else if state.session.voice_auto_paused {
                        state.steering_paused = true;
                    }
                }
                state.session.input.pop();
            }
        }
        KeyCode::Char(c) if is_plain_char => {
            if let Some(ctrl) = &state.session.running_control
                && state.session.recording.is_none()
            {
                if !ctrl.is_paused() {
                    ctrl.pause();
                    state.steering_paused = true;
                    state.session.stage = "PAUSED (STEERING)".to_string();
                } else if state.session.voice_auto_paused {
                    state.steering_paused = true;
                }
            }
            state.session.input.push(c);
        }
        _ => {}
    }
    false
}
