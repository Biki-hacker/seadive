use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Align2, Key, Layout, Margin, Sense, Stroke, pos2, vec2};
use seadive_core::{AppConfig, ConfigSource, save_config};
use seadive_intelligence::{
    download_icon_detect_model, find_provider_preset, resolve_icon_detect_model_path,
};
use seadive_memory::{MemoryStore, TaskDetail, TaskRecord, WorkflowRecord, default_database_path};
use seadive_runtime::CancelToken;
use seadive_safety::ApprovalMode;
use seadive_session::{
    BenchmarkReport, DoctorReport, KeyStoreError, ProviderSummary, ProviderTarget,
    ReleaseCheckResult, SessionEvent, SessionState, UpdateInstallReport, VisionStatusReport,
    VoiceStatusReport, build_doctor_report, build_provider_summaries_at,
    build_vision_status_report, build_voice_status_report, check_latest_release,
    install_release_update, prepare_moonshine_model, record_command_history, run_native_benchmarks,
    spawn_restarted_app, toggle_hands_free_mode, toggle_voice_capture,
};
use seadive_windows::{
    WindowBackdrop, WindowChromeOptions, apply_window_chrome, is_windows_11_or_newer,
    system_prefers_reduced_motion, system_uses_dark_mode,
};

use crate::components::{
    BtnVariant, ToastKind, ToastManager, agent_state_pill, beacon_needs_animation, button,
    classify_stage, icon_button,
};
use crate::icons::{Icon, paint_icon};
use crate::modals::{PaletteCommand, render_approval_modal, render_command_palette};
use crate::motion::{DUR_MODAL_IN_S, DUR_MODAL_OUT_S, DUR_PANEL_S, DUR_THEME_S, MotionEngine};
use crate::onboarding::{
    OnboardingAction, OnboardingState, OnboardingStep, render_onboarding_modal,
};
use crate::prefs::{GuiPrefs, MotionMode, ThemeMode, save_gui_prefs};
use crate::theme::{apply_palette, font_semibold, text_mono, text_page_title};
use crate::timeline::ExecutionTimeline;
use crate::tokens::{
    COMPACT_BREAKPOINT_W, ColorPalette, HEADER_HEIGHT, RADIUS_SM, SIDEBAR_COLLAPSED_W,
    SIDEBAR_EXPANDED_W, SPACE_2, SPACE_4, SPACE_6, with_alpha,
};
use crate::views::console::{self, ConsoleAction};
use crate::views::history::{self, HistoryAction, HistoryFilter};
use crate::views::providers::{
    self, ApiKeyDraft, CustomProviderDraft, ModelsPanelState, ProvidersAction,
};
use crate::views::settings::{self, RuntimeConfigDraft, SettingsAction};
use crate::views::workflows::{self, WorkflowAction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppTab {
    Console,
    History,
    Workflows,
    Providers,
    Settings,
}

impl AppTab {
    const ALL: [(Self, &'static str, Icon, &'static str); 5] = [
        (Self::Console, "Command Center", Icon::Command, "Ctrl+1"),
        (Self::History, "Activity", Icon::Clock, "Ctrl+2"),
        (Self::Workflows, "Workflows", Icon::Workflow, "Ctrl+3"),
        (Self::Providers, "Providers", Icon::Cpu, "F9"),
        (Self::Settings, "Settings", Icon::Settings, "Ctrl+,"),
    ];

    const fn index(self) -> usize {
        match self {
            Self::Console => 0,
            Self::History => 1,
            Self::Workflows => 2,
            Self::Providers => 3,
            Self::Settings => 4,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Console => "Command Center",
            Self::History => "Activity",
            Self::Workflows => "Workflows",
            Self::Providers => "Providers",
            Self::Settings => "Settings",
        }
    }
}

enum ExtraEvent {
    BenchmarkFinished(Box<Result<BenchmarkReport, String>>),
    IconDetectFinished(Result<PathBuf, String>),
    UpdateChecked(Box<Result<ReleaseCheckResult, String>>),
    UpdateInstalled(Box<Result<UpdateInstallReport, String>>),
}

pub struct SeadiveGuiApp {
    pub session: SessionState,
    rt: Arc<tokio::runtime::Runtime>,
    ev_tx: Sender<SessionEvent>,
    ev_rx: Receiver<SessionEvent>,
    extra_tx: Sender<ExtraEvent>,
    extra_rx: Receiver<ExtraEvent>,

    hwnd: isize,
    prefs: GuiPrefs,
    system_dark: bool,
    system_reduced: bool,
    last_dwm_dark: bool,
    last_theme_dark: Option<f32>,
    last_system_poll: Instant,
    mica_active: bool,
    renderer_label: &'static str,
    onboarding: Option<OnboardingState>,
    brand_logo: Option<egui::TextureHandle>,
    motion: MotionEngine,
    toasts: ToastManager,

    tab: AppTab,
    last_metrics: Instant,
    steering_paused: bool,
    input_focus_requested: bool,

    // Command Center & Timeline state
    timeline: ExecutionTimeline,
    expanded_timeline: HashSet<u64>,
    recent_home_tasks: Vec<TaskRecord>,

    // Command Palette (Ctrl+K)
    palette_open: bool,
    palette_query: String,
    palette_selected: usize,
    palette_focus_req: bool,

    // Providers state
    provider_summaries: Vec<ProviderSummary>,
    models_panel: Option<ModelsPanelState>,
    api_key_draft: Option<ApiKeyDraft>,
    custom_draft: Option<CustomProviderDraft>,
    provider_confirm_remove: Option<String>,
    last_enabled_key_modal: bool,

    // History state
    history_tasks: Vec<TaskRecord>,
    history_detail: Option<TaskDetail>,
    history_selected_id: Option<i64>,
    history_error: Option<String>,
    history_loaded: bool,
    history_query: String,
    history_filter: HistoryFilter,
    history_expanded_actions: HashSet<i64>,

    // Workflows state
    workflows: Vec<WorkflowRecord>,
    selected_workflow: Option<String>,
    workflows_error: Option<String>,
    workflows_loaded: bool,
    workflows_query: String,
    workflow_confirm_delete: Option<String>,

    // Settings & Diagnostics state
    config_draft: RuntimeConfigDraft,
    doctor_report: DoctorReport,
    voice_status: VoiceStatusReport,
    vision_status: VisionStatusReport,
    benchmark_running: bool,
    benchmark_result: Option<Result<BenchmarkReport, String>>,
    icon_downloading: bool,
    icon_status_msg: Option<String>,
    stt_status_msg: Option<String>,
    model_dir_override: Option<String>,

    // GitHub Releases self-updater state
    update_checking: bool,
    update_installing: bool,
    update_available: Option<ReleaseCheckResult>,
    update_ready_version: Option<String>,
    update_status_msg: Option<String>,
    restart_requested: bool,
}

impl SeadiveGuiApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        egui_ctx: &egui::Context,
        app_icon: Option<&egui::IconData>,
        hwnd: isize,
        prefs: GuiPrefs,
        system_dark: bool,
        system_reduced: bool,
        config: AppConfig,
        source: ConfigSource,
        config_path: Option<PathBuf>,
        env_keys: std::collections::HashMap<String, String>,
        model_dir_override: Option<String>,
        cdp_port: u16,
        max_turns: usize,
        approval_mode: ApprovalMode,
        renderer_label: &'static str,
        force_onboarding: bool,
    ) -> anyhow::Result<Self> {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?,
        );

        let doctor_report = build_doctor_report(env!("CARGO_PKG_VERSION"), config.clone(), source);
        let voice_status = build_voice_status_report(&config, model_dir_override.as_deref());
        let vision_status = build_vision_status_report(&config);
        let config_draft = RuntimeConfigDraft {
            timeout_ms: config.intelligence.timeout_ms,
            max_retries: config.intelligence.max_retries,
            log_level: config.logging.level,
            dirty: false,
        };

        let mut session = SessionState::new_with_runtime_env(
            &config,
            config_path,
            env_keys,
            cdp_port,
            max_turns,
            config.intelligence.vision_enabled,
            approval_mode,
        );
        session.refresh_system_metrics();

        // Event-driven wake bridge: calls `request_repaint()` ONLY when real background events arrive.
        let (bridge_tx, bridge_rx) = mpsc::channel::<SessionEvent>();
        let (ev_tx, ev_rx) = mpsc::channel::<SessionEvent>();
        let wake_ctx = egui_ctx.clone();
        let _ = std::thread::Builder::new()
            .name("seadive-gui-wake".to_string())
            .spawn(move || {
                while let Ok(ev) = bridge_rx.recv() {
                    if ev_tx.send(ev).is_err() {
                        break;
                    }
                    wake_ctx.request_repaint();
                }
            });

        let (extra_bridge_tx, extra_bridge_rx) = mpsc::channel::<ExtraEvent>();
        let (extra_tx, extra_rx) = mpsc::channel::<ExtraEvent>();
        let wake_ctx2 = egui_ctx.clone();
        let _ = std::thread::Builder::new()
            .name("seadive-gui-extra-wake".to_string())
            .spawn(move || {
                while let Ok(ev) = extra_bridge_rx.recv() {
                    if extra_tx.send(ev).is_err() {
                        break;
                    }
                    wake_ctx2.request_repaint();
                }
            });

        session.spawn_warmup(&rt, bridge_tx.clone(), false);
        let provider_summaries = build_provider_summaries_at(
            &session.active_config,
            &session.env_keys,
            session.config_path.as_deref(),
        );

        let initial_dark = prefs.theme_mode.resolves_dark(system_dark);
        let initial_reduced = prefs.motion_mode.is_reduced(system_reduced);
        let initial_sidebar_w = if prefs.sidebar_collapsed {
            SIDEBAR_COLLAPSED_W
        } else {
            SIDEBAR_EXPANDED_W
        };
        let mica_active = prefs.use_mica && is_windows_11_or_newer();
        let brand_logo = app_icon.map(|icon| {
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            egui_ctx.load_texture(
                "seadive_brand_logo",
                color_image,
                egui::TextureOptions::LINEAR,
            )
        });

        let show_onboarding = force_onboarding
            || (!prefs.onboarding_completed
                && !session.credential_present
                && !session.auth_optional);
        let onboarding = show_onboarding.then(|| {
            OnboardingState::new(
                session
                    .active_config
                    .intelligence
                    .preset
                    .as_deref()
                    .unwrap_or("openai"),
                &session.model,
            )
        });

        let mut app = Self {
            session,
            rt,
            ev_tx: bridge_tx,
            ev_rx,
            extra_tx: extra_bridge_tx,
            extra_rx,
            hwnd,
            prefs,
            system_dark,
            system_reduced,
            last_dwm_dark: initial_dark,
            last_theme_dark: Some(if initial_dark { 1.0 } else { 0.0 }),
            last_system_poll: Instant::now(),
            mica_active,
            renderer_label,
            onboarding,
            brand_logo,
            motion: MotionEngine::new(initial_dark, initial_sidebar_w, initial_reduced),
            toasts: ToastManager::default(),
            tab: AppTab::Console,
            last_metrics: Instant::now(),
            steering_paused: false,
            input_focus_requested: true,
            timeline: ExecutionTimeline::new(),
            expanded_timeline: HashSet::new(),
            recent_home_tasks: Vec::new(),
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            palette_focus_req: false,
            provider_summaries,
            models_panel: None,
            api_key_draft: None,
            custom_draft: None,
            provider_confirm_remove: None,
            last_enabled_key_modal: false,
            history_tasks: Vec::new(),
            history_detail: None,
            history_selected_id: None,
            history_error: None,
            history_loaded: false,
            history_query: String::new(),
            history_filter: HistoryFilter::All,
            history_expanded_actions: HashSet::new(),
            workflows: Vec::new(),
            selected_workflow: None,
            workflows_error: None,
            workflows_loaded: false,
            workflows_query: String::new(),
            workflow_confirm_delete: None,
            config_draft,
            doctor_report,
            voice_status,
            vision_status,
            benchmark_running: false,
            benchmark_result: None,
            icon_downloading: false,
            icon_status_msg: None,
            stt_status_msg: None,
            model_dir_override,
            update_checking: false,
            update_installing: false,
            update_available: None,
            update_ready_version: None,
            update_status_msg: None,
            restart_requested: false,
        };
        app.refresh_recent_home_tasks();
        if app.session.active_config.preferences.auto_check_updates {
            app.check_for_updates(true);
        }
        Ok(app)
    }

    fn persist_prefs(&mut self) {
        if let Err(err) = save_gui_prefs(&self.prefs) {
            self.toasts.push(
                ToastKind::Warning,
                format!("Could not save UI preferences: {err}"),
            );
        }
    }

    fn switch_tab(&mut self, next: AppTab) {
        if self.tab != next {
            self.tab = next;
            self.motion.trigger_view_enter(next.index());
            match next {
                AppTab::Console => self.refresh_recent_home_tasks(),
                AppTab::Providers => self.refresh_providers(),
                AppTab::History => self.refresh_history(),
                AppTab::Workflows => self.refresh_workflows(),
                AppTab::Settings => self.refresh_diagnostics(),
            }
        }
    }

    fn sync_dwm_chrome(&mut self, dark: bool) {
        if dark == self.last_dwm_dark {
            return;
        }
        self.last_dwm_dark = dark;
        let p = if dark {
            ColorPalette::DARK
        } else {
            ColorPalette::LIGHT
        };
        let _ = apply_window_chrome(
            self.hwnd,
            &WindowChromeOptions {
                dark,
                caption_rgb: Some(p.caption_rgb()),
                border_rgb: Some(p.border_rgb()),
                text_rgb: Some(p.text_rgb()),
                backdrop: if self.mica_active {
                    WindowBackdrop::Mica
                } else {
                    WindowBackdrop::None
                },
                round_corners: true,
                extend_frame: self.mica_active,
            },
        );
    }

    fn toggle_theme_quick(&mut self) {
        let currently_dark = self.prefs.theme_mode.resolves_dark(self.system_dark);
        self.prefs.theme_mode = if currently_dark {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        self.persist_prefs();
        self.toasts.push(
            ToastKind::Info,
            format!("Switched to {} theme", self.prefs.theme_mode.label()),
        );
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.ev_rx.try_recv() {
            if self.session.is_stale_hands_free_event(&ev) {
                let _ = self.session.apply_event(ev);
                continue;
            }
            self.timeline.record_event(&ev);
            match ev {
                SessionEvent::ProviderModelsLoaded { request_id, models } => {
                    if request_id == self.session.provider_fetch_seq {
                        if let Some(panel) = self.models_panel.as_mut() {
                            panel.loading = false;
                            match &models {
                                Ok(list) => {
                                    panel.error = list.is_empty().then(|| {
                                        "Endpoint returned 0 listed models; enter a model ID manually below."
                                            .to_string()
                                    });
                                    panel.models = list.clone();
                                }
                                Err(err) => {
                                    panel.error = Some(err.clone());
                                }
                            }
                        }
                        if let Some(ob) = self.onboarding.as_mut()
                            && ob.models_loading
                        {
                            ob.models_loading = false;
                            match models {
                                Ok(list) => {
                                    ob.models_error = list.is_empty().then(|| {
                                        "Endpoint returned 0 listed models; enter a model ID manually."
                                            .to_string()
                                    });
                                    if !list.is_empty()
                                        && !list.iter().any(|m| m.id == ob.model_id.trim())
                                    {
                                        ob.model_id = list[0].id.clone();
                                    }
                                    ob.fetched_models = list;
                                }
                                Err(err) => {
                                    ob.models_error = Some(err);
                                }
                            }
                        }
                    }
                }
                other => {
                    if let SessionEvent::TaskFinished {
                        final_state, error, ..
                    } = &other
                    {
                        self.steering_paused = false;
                        self.history_loaded = false;
                        if error.is_some() {
                            self.toasts.push(
                                if *final_state == seadive_core::TaskState::Cancelled {
                                    ToastKind::Warning
                                } else {
                                    ToastKind::Error
                                },
                                format!("Task {final_state}"),
                            );
                        } else {
                            self.toasts
                                .push(ToastKind::Success, "Task completed and verified");
                        }
                    }
                    if matches!(other, SessionEvent::VoiceModelReady(_)) {
                        self.stt_status_msg = None;
                        self.refresh_diagnostics();
                        self.toasts
                            .push(ToastKind::Success, "Moonshine STT model ready");
                    } else if let SessionEvent::VoiceError {
                        error,
                        hands_free_gen,
                    } = &other
                    {
                        let active_hf = hands_free_gen.is_some_and(|g| {
                            self.session.hands_free_enabled && g == self.session.hands_free_gen
                        });
                        if hands_free_gen.is_none() || active_hf {
                            self.stt_status_msg = Some(format!("Voice/STT error: {error}"));
                            self.refresh_diagnostics();
                            self.toasts
                                .push(ToastKind::Error, format!("Voice/STT error: {error}"));
                        }
                    }
                    if let Some(cmd) = self.session.apply_event(other) {
                        record_command_history(&mut self.session, &cmd);
                        self.timeline.push_command(&cmd);
                        self.session.start_task_execution(
                            &self.rt,
                            &cmd,
                            "desktop_gui",
                            self.ev_tx.clone(),
                        );
                    }
                }
            }
        }

        while let Ok(ev) = self.extra_rx.try_recv() {
            match ev {
                ExtraEvent::BenchmarkFinished(res) => {
                    self.benchmark_running = false;
                    match &*res {
                        Ok(_) => self
                            .toasts
                            .push(ToastKind::Success, "Runtime benchmark completed"),
                        Err(e) => self
                            .toasts
                            .push(ToastKind::Error, format!("Benchmark failed: {e}")),
                    }
                    self.benchmark_result = Some(*res);
                }
                ExtraEvent::IconDetectFinished(res) => {
                    self.icon_downloading = false;
                    match res {
                        Ok(path) => {
                            self.icon_status_msg =
                                Some(format!("Installed icon_detect ONNX at {}", path.display()));
                            self.refresh_diagnostics();
                            self.toasts
                                .push(ToastKind::Success, "icon_detect model installed");
                        }
                        Err(err) => {
                            self.icon_status_msg = Some(format!("Download failed: {err}"));
                            self.toasts
                                .push(ToastKind::Error, "icon_detect download failed");
                        }
                    }
                }
                ExtraEvent::UpdateChecked(res) => {
                    self.update_checking = false;
                    match *res {
                        Ok(rel) if rel.update_available => {
                            self.update_status_msg = Some(format!(
                                "Update v{} available (current v{}).",
                                rel.latest_version, rel.current_version
                            ));
                            self.toasts.push(
                                ToastKind::Info,
                                format!(
                                    "Update v{} available — open Settings to install",
                                    rel.latest_version
                                ),
                            );
                            self.update_available = Some(rel);
                        }
                        Ok(rel) => {
                            self.update_status_msg =
                                Some(format!("You are up to date (v{}).", rel.current_version));
                            self.update_available = Some(rel);
                        }
                        Err(err) => {
                            self.update_status_msg = Some(format!("Update check failed: {err}"));
                        }
                    }
                }
                ExtraEvent::UpdateInstalled(res) => {
                    self.update_installing = false;
                    match *res {
                        Ok(rep) => {
                            let mut note = format!(
                                "Installed v{}. Click Restart App to finish updating.",
                                rep.version
                            );
                            if let Some(extra) = rep.cli_note {
                                note.push_str(&format!(" {extra}"));
                            }
                            if let Some(extra) = rep.registry_note {
                                note.push_str(&format!(" {extra}"));
                            }
                            self.update_ready_version = Some(rep.version.clone());
                            self.update_status_msg = Some(note);
                            self.toasts.push(
                                ToastKind::Success,
                                format!("Updated to v{} — click Restart App", rep.version),
                            );
                        }
                        Err(err) => {
                            self.update_status_msg = Some(format!("Update failed: {err}"));
                            self.toasts
                                .push(ToastKind::Error, format!("Update failed: {err}"));
                        }
                    }
                }
            }
        }
    }

    fn shared_memory_store(&mut self) -> Result<Arc<MemoryStore>, String> {
        if let Some(store) = &self.session.shared_memory {
            return Ok(Arc::clone(store));
        }
        let db_path = default_database_path(&self.session.active_config);
        let store = Arc::new(MemoryStore::open(&db_path).map_err(|err| err.to_string())?);
        self.session.shared_memory = Some(Arc::clone(&store));
        Ok(store)
    }

    fn refresh_recent_home_tasks(&mut self) {
        if let Ok(store) = self.shared_memory_store()
            && let Ok(tasks) = store.list_recent_tasks(5)
        {
            self.recent_home_tasks = tasks;
        }
    }

    fn refresh_providers(&mut self) {
        self.provider_summaries = build_provider_summaries_at(
            &self.session.active_config,
            &self.session.env_keys,
            self.session.config_path.as_deref(),
        );
    }

    fn refresh_history(&mut self) {
        match self.shared_memory_store() {
            Ok(store) => match store.list_recent_tasks(100) {
                Ok(tasks) => {
                    self.history_tasks = tasks;
                    self.history_error = None;
                }
                Err(err) => self.history_error = Some(err.to_string()),
            },
            Err(err) => self.history_error = Some(err),
        }
        self.history_loaded = true;
    }

    fn load_task_detail(&mut self, task_id: i64) {
        self.history_selected_id = Some(task_id);
        if let Ok(store) = self.shared_memory_store() {
            match store.get_task_detail(task_id) {
                Ok(detail) => {
                    self.history_detail = Some(detail);
                    self.history_error = None;
                }
                Err(err) => self.history_error = Some(err.to_string()),
            }
        }
    }

    fn refresh_workflows(&mut self) {
        match self.shared_memory_store() {
            Ok(store) => match store.list_workflows(100) {
                Ok(list) => {
                    self.workflows = list;
                    self.workflows_error = None;
                }
                Err(err) => self.workflows_error = Some(err.to_string()),
            },
            Err(err) => self.workflows_error = Some(err),
        }
        self.workflows_loaded = true;
    }

    fn refresh_diagnostics(&mut self) {
        self.doctor_report.config = self.session.active_config.clone();
        self.voice_status = build_voice_status_report(
            &self.session.active_config,
            self.model_dir_override.as_deref(),
        );
        self.vision_status = build_vision_status_report(&self.session.active_config);
    }

    fn open_models_for(&mut self, target: ProviderTarget) {
        let manual_default = if self
            .session
            .active_config
            .intelligence
            .base_url
            .trim_end_matches('/')
            .eq_ignore_ascii_case(target.base_url.trim_end_matches('/'))
        {
            self.session.active_config.intelligence.model.clone()
        } else if let Some(preset) = find_provider_preset(&target.id) {
            preset.default_model.to_string()
        } else {
            self.session
                .active_config
                .intelligence
                .custom_providers
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(&target.id))
                .and_then(|c| c.default_model.clone())
                .unwrap_or_default()
        };
        let _ = self
            .session
            .start_models_fetch(&self.rt, &self.ev_tx, &target);
        self.models_panel = Some(ModelsPanelState {
            target,
            loading: true,
            error: None,
            models: Vec::new(),
            filter: String::new(),
            manual_model: manual_default,
        });
    }

    fn submit_command_or_steer(&mut self) {
        if self.session.recording.is_some() {
            toggle_voice_capture(&self.rt, &mut self.session, self.ev_tx.clone());
            return;
        }
        if self.session.running_control.is_some() {
            let cmd = self.session.input.trim().to_string();
            self.session.input.clear();
            self.session.history_cursor = None;
            self.steering_paused = false;
            if !cmd.is_empty() {
                record_command_history(&mut self.session, &cmd);
                self.session.apply_mid_flight_steering(&cmd);
            } else if let Some(ctrl) = &self.session.running_control {
                if ctrl.is_paused() {
                    self.session.resume_paused_task("Resumed paused task.");
                } else if self.session.approval_mode == ApprovalMode::Guide {
                    ctrl.steer("next");
                    self.session.push_log("  [Guide] Advanced to next step.");
                }
            }
            return;
        }
        if !self.session.is_busy() {
            let cmd = self.session.input.trim().to_string();
            self.session.input.clear();
            self.session.history_cursor = None;
            if !cmd.is_empty() {
                record_command_history(&mut self.session, &cmd);
                self.session.push_log(format!("Command: \"{cmd}\""));
                self.timeline.push_command(&cmd);
                self.session.start_task_execution(
                    &self.rt,
                    &cmd,
                    "desktop_gui",
                    self.ev_tx.clone(),
                );
            }
        }
    }

    fn check_for_updates(&mut self, silent: bool) {
        if self.update_checking || self.update_installing {
            return;
        }
        self.update_checking = true;
        if !silent {
            self.update_status_msg = Some("Checking GitHub Releases…".to_string());
        }
        let version = self.session.version.clone();
        let tx = self.extra_tx.clone();
        self.rt.spawn(async move {
            let res = check_latest_release(&version, &CancelToken::new()).await;
            let _ = tx.send(ExtraEvent::UpdateChecked(Box::new(res)));
        });
    }

    fn install_pending_update(&mut self) {
        if self.update_installing {
            return;
        }
        let Some(rel) = self.update_available.clone().filter(|r| r.update_available) else {
            return;
        };
        self.update_installing = true;
        self.update_status_msg = Some(format!("Downloading & verifying v{}…", rel.latest_version));
        let tx = self.extra_tx.clone();
        self.rt.spawn(async move {
            let res = install_release_update(&rel, true, &CancelToken::new()).await;
            let _ = tx.send(ExtraEvent::UpdateInstalled(Box::new(res)));
        });
    }

    fn run_benchmark(&mut self) {
        if self.benchmark_running {
            return;
        }
        self.benchmark_running = true;
        let tx = self.extra_tx.clone();
        let _ = std::thread::Builder::new()
            .name("seadive-gui-bench".to_string())
            .spawn(move || {
                let res = run_native_benchmarks(10, false).map_err(|e| e.to_string());
                let _ = tx.send(ExtraEvent::BenchmarkFinished(Box::new(res)));
            });
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Q)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        if self.onboarding.is_some() {
            return;
        }

        if self.session.pending_approval.is_some() {
            let approve = ctx.input(|i| i.key_pressed(Key::Y) || i.key_pressed(Key::Enter));
            let deny = ctx.input(|i| i.key_pressed(Key::N) || i.key_pressed(Key::Escape));
            if approve {
                let _ = self.session.respond_approval(true, "");
                self.toasts.push(ToastKind::Info, "Action approved");
            } else if deny {
                let _ = self
                    .session
                    .respond_approval(false, "denied by user in desktop GUI");
                self.toasts.push(ToastKind::Warning, "Action denied");
            }
            return;
        }

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::K)) {
            self.palette_open = !self.palette_open;
            if self.palette_open {
                self.palette_query.clear();
                self.palette_selected = 0;
                self.palette_focus_req = true;
            }
            return;
        }
        if self.palette_open {
            return;
        }

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Num1)) {
            self.switch_tab(AppTab::Console);
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Num2)) {
            self.switch_tab(AppTab::History);
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Num3)) {
            self.switch_tab(AppTab::Workflows);
        } else if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Num4)) {
            self.switch_tab(AppTab::Providers);
        } else if ctx
            .input(|i| i.modifiers.ctrl && (i.key_pressed(Key::Num5) || i.key_pressed(Key::Comma)))
        {
            self.switch_tab(AppTab::Settings);
        }

        if ctx.input(|i| i.key_pressed(Key::F2)) {
            toggle_voice_capture(&self.rt, &mut self.session, self.ev_tx.clone());
        }
        if ctx.input(|i| i.key_pressed(Key::F3)) {
            self.switch_tab(AppTab::Settings);
        }
        if ctx.input(|i| i.key_pressed(Key::F4)) {
            let on = self.session.toggle_vision();
            self.toasts.push(
                ToastKind::Info,
                if on {
                    "Vision capture enabled"
                } else {
                    "Vision capture disabled"
                },
            );
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            self.session
                .cancel_active_task("Cancellation requested by user.");
            self.steering_paused = false;
        }
        if ctx.input(|i| i.key_pressed(Key::F6)) {
            let next = self.session.cycle_approval_mode();
            self.toasts
                .push(ToastKind::Info, format!("Mode: {}", next.label()));
        }
        if ctx.input(|i| i.key_pressed(Key::F7)) {
            toggle_hands_free_mode(&self.rt, &mut self.session, self.ev_tx.clone());
        }
        if ctx.input(|i| i.key_pressed(Key::F8)) {
            self.session.clear_overlay();
            self.session.push_log("Screen overlay cleared.");
        }
        if ctx.input(|i| i.key_pressed(Key::F9) || (i.modifiers.ctrl && i.key_pressed(Key::P))) {
            self.switch_tab(AppTab::Providers);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.session.sticky_overlay_active {
                self.session.clear_overlay();
                self.session.push_log("Screen overlay cleared.");
            } else if self.steering_paused
                && !self.session.hands_free_paused
                && !self.session.voice_auto_paused
                && self.session.resume_paused_task("Resumed paused task.")
            {
                self.steering_paused = false;
            }
        }
    }

    fn execute_palette_command(&mut self, cmd: PaletteCommand) {
        match cmd {
            PaletteCommand::NavConsole => self.switch_tab(AppTab::Console),
            PaletteCommand::NavHistory => self.switch_tab(AppTab::History),
            PaletteCommand::NavWorkflows => self.switch_tab(AppTab::Workflows),
            PaletteCommand::NavProviders => self.switch_tab(AppTab::Providers),
            PaletteCommand::NavSettings => self.switch_tab(AppTab::Settings),
            PaletteCommand::ToggleTheme => self.toggle_theme_quick(),
            PaletteCommand::ToggleReducedMotion => {
                let reduced = self.prefs.motion_mode.is_reduced(self.system_reduced);
                self.prefs.motion_mode = if reduced {
                    MotionMode::Full
                } else {
                    MotionMode::Reduced
                };
                self.persist_prefs();
                self.toasts.push(
                    ToastKind::Info,
                    format!("Motion: {}", self.prefs.motion_mode.label()),
                );
            }
            PaletteCommand::ToggleVision => {
                let on = self.session.toggle_vision();
                self.toasts.push(
                    ToastKind::Info,
                    if on {
                        "Vision capture enabled"
                    } else {
                        "Vision capture disabled"
                    },
                );
            }
            PaletteCommand::CycleApprovalMode => {
                let next = self.session.cycle_approval_mode();
                self.toasts
                    .push(ToastKind::Info, format!("Mode: {}", next.label()));
            }
            PaletteCommand::TogglePtt => {
                toggle_voice_capture(&self.rt, &mut self.session, self.ev_tx.clone());
            }
            PaletteCommand::ToggleHandsFree => {
                toggle_hands_free_mode(&self.rt, &mut self.session, self.ev_tx.clone());
            }
            PaletteCommand::PrepareStt => {
                prepare_moonshine_model(&self.rt, &mut self.session, self.ev_tx.clone());
            }
            PaletteCommand::ClearOverlay => {
                self.session.clear_overlay();
            }
            PaletteCommand::RunBenchmark => {
                self.switch_tab(AppTab::Settings);
                self.run_benchmark();
            }
            PaletteCommand::OpenOnboarding => {
                self.open_onboarding();
            }
        }
    }

    fn open_onboarding(&mut self) {
        self.refresh_providers();
        self.onboarding = Some(OnboardingState::new(
            self.session
                .active_config
                .intelligence
                .preset
                .as_deref()
                .unwrap_or("openai"),
            &self.session.model,
        ));
    }

    fn complete_onboarding(&mut self) {
        self.onboarding = None;
        self.prefs.onboarding_completed = true;
        self.persist_prefs();
        self.refresh_providers();
        self.refresh_diagnostics();
        self.switch_tab(AppTab::Console);
        self.input_focus_requested = true;
    }

    fn handle_onboarding_actions(&mut self, actions: Vec<OnboardingAction>) {
        for act in actions {
            match act {
                OnboardingAction::Skip | OnboardingAction::Finish => {
                    self.complete_onboarding();
                    return;
                }
                OnboardingAction::SetTheme(mode) => {
                    self.prefs.theme_mode = mode;
                    self.persist_prefs();
                }
                OnboardingAction::SetApprovalMode(mode) => {
                    self.session.set_approval_mode(mode);
                }
                OnboardingAction::FetchModels => {
                    let Some(mut ob) = self.onboarding.take() else {
                        continue;
                    };
                    if let Some(target) = ob.selected_target(&self.provider_summaries) {
                        if !seadive_core::is_allowed_provider_url(&target.base_url) {
                            ob.models_error = Some(
                                "Base URL must use https:// (or http:// for localhost / 127.0.0.1 / [::1])."
                                    .to_string(),
                            );
                            self.onboarding = Some(ob);
                            continue;
                        }
                        let typed_key = ob.api_key.trim().to_string();
                        if !typed_key.is_empty() && !ob.use_custom {
                            if let Err(err) = self.session.update_api_key(
                                &self.rt,
                                &target.credential_target,
                                &typed_key,
                            ) {
                                ob.models_error = Some(err.to_string());
                                self.onboarding = Some(ob);
                                continue;
                            }
                            self.refresh_providers();
                        }
                        ob.models_loading = true;
                        ob.models_error = None;
                        ob.fetched_models.clear();
                        if ob.use_custom && !typed_key.is_empty() {
                            self.session.provider_fetch_seq =
                                self.session.provider_fetch_seq.saturating_add(1);
                            let request_id = self.session.provider_fetch_seq;
                            let base_url = target.base_url.clone();
                            let timeout = Duration::from_millis(
                                self.session
                                    .active_config
                                    .intelligence
                                    .timeout_ms
                                    .max(8_000),
                            );
                            let tx = self.ev_tx.clone();
                            self.rt.spawn(async move {
                                let cancel = CancelToken::new();
                                let models = seadive_intelligence::fetch_compatible_models(
                                    &base_url,
                                    Some(&typed_key),
                                    timeout,
                                    &cancel,
                                )
                                .await
                                .map_err(|e| seadive_session::format_user_error(&e.to_string()));
                                let _ = tx.send(SessionEvent::ProviderModelsLoaded {
                                    request_id,
                                    models,
                                });
                            });
                        } else {
                            let _ = self
                                .session
                                .start_models_fetch(&self.rt, &self.ev_tx, &target);
                        }
                    }
                    self.onboarding = Some(ob);
                }
                OnboardingAction::SaveProviderAndContinue => {
                    let Some(mut ob) = self.onboarding.take() else {
                        continue;
                    };
                    ob.error = None;
                    let model_id = ob.model_id.trim().to_string();
                    if model_id.is_empty() {
                        ob.error = Some("Enter a model ID (or click Fetch /models).".to_string());
                        self.onboarding = Some(ob);
                        continue;
                    }
                    if ob.use_custom {
                        let name = ob.custom_name.trim().to_string();
                        let base_url = ob.custom_base_url.trim().to_string();
                        let api_key = ob.api_key.trim().to_string();
                        if name.is_empty() || base_url.is_empty() {
                            ob.error = Some("Enter both a custom name and base URL.".to_string());
                            self.onboarding = Some(ob);
                            continue;
                        }
                        match self.session.add_custom_provider(
                            &name,
                            &base_url,
                            Some(&model_id),
                            (!api_key.is_empty()).then_some(api_key.as_str()),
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
                                match self
                                    .session
                                    .activate_provider_and_model(&self.rt, &target, &model_id)
                                {
                                    Ok(()) => {
                                        self.refresh_providers();
                                        self.refresh_diagnostics();
                                        ob.step = OnboardingStep::Ready;
                                        self.toasts.push(
                                            ToastKind::Success,
                                            format!("Connected {} · {model_id}", target.name),
                                        );
                                    }
                                    Err(err) => ob.error = Some(err.to_string()),
                                }
                            }
                            Err(err) => ob.error = Some(err.to_string()),
                        }
                    } else {
                        let Some(target) = ob.selected_target(&self.provider_summaries) else {
                            ob.error = Some("Select a provider preset.".to_string());
                            self.onboarding = Some(ob);
                            continue;
                        };
                        let typed_key = ob.api_key.trim().to_string();
                        if !typed_key.is_empty()
                            && let Err(err) = self.session.update_api_key(
                                &self.rt,
                                &target.credential_target,
                                &typed_key,
                            )
                        {
                            ob.error = Some(err.to_string());
                            self.onboarding = Some(ob);
                            continue;
                        }
                        self.refresh_providers();
                        let has_key = self
                            .provider_summaries
                            .iter()
                            .find(|s| s.id.eq_ignore_ascii_case(&target.id))
                            .is_some_and(|s| s.credential_present);
                        if !has_key && !target.auth_optional {
                            ob.error = Some(format!(
                                "Enter an API key for {} (or click Configure Later).",
                                target.name
                            ));
                            self.onboarding = Some(ob);
                            continue;
                        }
                        match self
                            .session
                            .activate_provider_and_model(&self.rt, &target, &model_id)
                        {
                            Ok(()) => {
                                self.refresh_providers();
                                self.refresh_diagnostics();
                                ob.step = OnboardingStep::Ready;
                                self.toasts.push(
                                    ToastKind::Success,
                                    format!("Connected {} · {model_id}", target.name),
                                );
                            }
                            Err(err) => ob.error = Some(err.to_string()),
                        }
                    }
                    self.onboarding = Some(ob);
                }
                OnboardingAction::PrepareStt => {
                    prepare_moonshine_model(&self.rt, &mut self.session, self.ev_tx.clone());
                }
                OnboardingAction::DownloadIconDetect => {
                    if !self.icon_downloading {
                        self.icon_downloading = true;
                        let dest = resolve_icon_detect_model_path(
                            self.session.active_config.paths.data_dir.as_deref(),
                        );
                        let tx = self.extra_tx.clone();
                        self.rt.spawn(async move {
                            let res = download_icon_detect_model(&dest, &CancelToken::new())
                                .await
                                .map_err(|e| e.to_string());
                            let _ = tx.send(ExtraEvent::IconDetectFinished(res));
                        });
                    }
                }
            }
        }
    }

    fn render_sidebar(&mut self, ui: &mut egui::Ui, p: &ColorPalette, collapsed: bool) {
        ui.vertical(|ui| {
            // Brand header mark (Seadive sailboat logo).
            let brand_h = 44.0;
            let (brand_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), brand_h), Sense::hover());
            let mark_x = if collapsed {
                brand_rect.center().x
            } else {
                brand_rect.left() + 19.0
            };
            let mark_rect =
                egui::Rect::from_center_size(pos2(mark_x, brand_rect.center().y), vec2(26.0, 26.0));
            if let Some(tex) = &self.brand_logo {
                ui.painter().image(
                    tex.id(),
                    mark_rect,
                    egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            } else {
                ui.painter().rect_filled(mark_rect, 6.0, p.accent_subtle);
                ui.painter().rect_stroke(
                    mark_rect,
                    6.0,
                    Stroke::new(1.0, with_alpha(p.accent, 110)),
                    egui::StrokeKind::Inside,
                );
                paint_icon(
                    ui.painter(),
                    mark_rect.shrink(5.0),
                    Icon::Command,
                    p.accent,
                    2.0,
                );
            }
            if !collapsed {
                ui.painter().text(
                    pos2(brand_rect.left() + 40.0, brand_rect.center().y - 1.0),
                    Align2::LEFT_CENTER,
                    "Seadive",
                    font_semibold(14.5),
                    p.text_primary,
                );
            }

            ui.add_space(SPACE_2);

            // Animated sliding active indicator behind the selected sidebar item.
            let item_h = 34.0;
            let item_gap = 4.0;
            let nav_origin_y = ui.cursor().top();
            let slide_idx = self.motion.nav_pill_index.value();
            let pill_rect = egui::Rect::from_min_size(
                pos2(
                    ui.cursor().left(),
                    nav_origin_y + slide_idx * (item_h + item_gap),
                ),
                vec2(ui.available_width(), item_h),
            );
            ui.painter()
                .rect_filled(pill_rect, RADIUS_SM as f32, p.accent_subtle);
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    pos2(pill_rect.left() + 1.0, pill_rect.top() + 8.0),
                    vec2(2.5, item_h - 16.0),
                ),
                1.2,
                p.accent,
            );

            ui.spacing_mut().item_spacing.y = item_gap;
            for (tab, label, icon, shortcut) in AppTab::ALL {
                let selected = self.tab == tab;
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), item_h), Sense::click());
                if !selected && resp.hovered() {
                    ui.painter()
                        .rect_filled(rect, RADIUS_SM as f32, p.hover_overlay);
                }
                let fg = if selected {
                    p.accent
                } else if resp.hovered() {
                    p.text_primary
                } else {
                    p.text_secondary
                };
                let ic_x = if collapsed {
                    rect.center().x
                } else {
                    rect.left() + 18.0
                };
                paint_icon(
                    ui.painter(),
                    egui::Rect::from_center_size(pos2(ic_x, rect.center().y), vec2(16.0, 16.0)),
                    icon,
                    fg,
                    if selected { 1.8 } else { 1.55 },
                );
                if !collapsed {
                    ui.painter().text(
                        pos2(rect.left() + 36.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        label,
                        if selected {
                            font_semibold(12.8)
                        } else {
                            egui::FontId::new(12.8, egui::FontFamily::Proportional)
                        },
                        if selected { p.text_primary } else { fg },
                    );
                }
                let resp = if collapsed {
                    resp.on_hover_text(format!("{label} ({shortcut})"))
                } else {
                    resp.on_hover_text(shortcut)
                };
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.switch_tab(tab);
                }
            }

            // Bottom operational summary + collapse toggle.
            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                ui.add_space(SPACE_2);
                ui.horizontal(|ui| {
                    if icon_button(
                        ui,
                        p,
                        Icon::SidebarToggle,
                        false,
                        if collapsed {
                            "Expand sidebar"
                        } else {
                            "Collapse sidebar"
                        },
                    )
                    .clicked()
                    {
                        self.prefs.sidebar_collapsed = !self.prefs.sidebar_collapsed;
                        self.persist_prefs();
                    }
                    if !collapsed {
                        ui.label(text_mono(
                            format!("v{}", self.session.version),
                            p.text_muted,
                        ));
                    }
                });
                ui.add_space(SPACE_2);

                if !collapsed {
                    let key_col = if self.session.credential_present {
                        p.success
                    } else if self.session.auth_optional {
                        p.info
                    } else {
                        p.error
                    };
                    let stt_col = if self.session.local_stt.is_some() || self.session.stt_ready {
                        p.success
                    } else {
                        p.warning
                    };
                    let (card_rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
                    ui.painter()
                        .rect_filled(card_rect, RADIUS_SM as f32, p.bg_surface);
                    ui.painter().rect_stroke(
                        card_rect,
                        RADIUS_SM as f32,
                        Stroke::new(1.0, p.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                    let key_label = if self.session.credential_present {
                        "Provider connected"
                    } else if self.session.auth_optional {
                        "Local / optional key"
                    } else {
                        "API key missing"
                    };
                    let stt_label = if self.session.local_stt.is_some() {
                        "Voice STT loaded"
                    } else if self.session.stt_ready {
                        "Voice STT ready"
                    } else {
                        "Voice STT missing"
                    };
                    let row1_y = card_rect.top() + 17.0;
                    let row2_y = card_rect.top() + 35.0;
                    ui.painter()
                        .circle_filled(pos2(card_rect.left() + 14.0, row1_y), 3.2, key_col);
                    ui.painter().text(
                        pos2(card_rect.left() + 24.0, row1_y),
                        Align2::LEFT_CENTER,
                        key_label,
                        font_semibold(11.0),
                        p.text_secondary,
                    );
                    ui.painter()
                        .circle_filled(pos2(card_rect.left() + 14.0, row2_y), 3.2, stt_col);
                    ui.painter().text(
                        pos2(card_rect.left() + 24.0, row2_y),
                        Align2::LEFT_CENTER,
                        stt_label,
                        font_semibold(11.0),
                        p.text_secondary,
                    );
                    ui.add_space(SPACE_2);
                }
            });
        });
    }

    fn render_header(&mut self, ui: &mut egui::Ui, p: &ColorPalette) {
        ui.horizontal(|ui| {
            ui.set_height(HEADER_HEIGHT - 16.0);
            ui.label(text_page_title(self.tab.title(), p));
            if self.tab != AppTab::Console {
                let stage = if let Some(started) = self.session.recording_started {
                    format!("LISTENING ({:.1}s)", started.elapsed().as_secs_f32())
                } else {
                    self.session.stage.clone()
                };
                let kind = classify_stage(&stage, self.session.recording.is_some());
                if kind != crate::components::BeaconKind::Idle {
                    ui.add_space(SPACE_2);
                    agent_state_pill(
                        ui,
                        p,
                        &stage,
                        kind,
                        self.motion.pulse_clock_s(),
                        self.motion.reduced,
                    );
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                let is_dark = self.prefs.theme_mode.resolves_dark(self.system_dark);
                if icon_button(
                    ui,
                    p,
                    if is_dark { Icon::Sun } else { Icon::Moon },
                    false,
                    if is_dark {
                        "Switch to Warm Alabaster light theme"
                    } else {
                        "Switch to Obsidian Slate dark theme"
                    },
                )
                .clicked()
                {
                    self.toggle_theme_quick();
                }

                // Compact Quick Jump button with exact intrinsic width (safe inside right_to_left).
                let jump_rect_size = vec2(118.0, 26.0);
                let (jrect, jresp) = ui.allocate_exact_size(jump_rect_size, Sense::click());
                if ui.is_rect_visible(jrect) {
                    let bg = if jresp.hovered() {
                        p.bg_surface_elevated
                    } else {
                        p.bg_recessed
                    };
                    let brd = if jresp.hovered() {
                        p.border_strong
                    } else {
                        p.border_subtle
                    };
                    ui.painter().rect_filled(jrect, RADIUS_SM as f32, bg);
                    ui.painter().rect_stroke(
                        jrect,
                        RADIUS_SM as f32,
                        Stroke::new(1.0, brd),
                        egui::StrokeKind::Inside,
                    );
                    paint_icon(
                        ui.painter(),
                        egui::Rect::from_center_size(
                            pos2(jrect.left() + 14.0, jrect.center().y),
                            vec2(12.5, 12.5),
                        ),
                        Icon::Search,
                        p.text_muted,
                        1.5,
                    );
                    ui.painter().text(
                        pos2(jrect.left() + 26.0, jrect.center().y),
                        Align2::LEFT_CENTER,
                        "Jump",
                        font_semibold(11.5),
                        p.text_muted,
                    );
                    let kcap_rect = egui::Rect::from_center_size(
                        pos2(jrect.right() - 28.0, jrect.center().y),
                        vec2(44.0, 17.0),
                    );
                    ui.painter().rect_filled(kcap_rect, 4.0, p.bg_surface);
                    ui.painter().rect_stroke(
                        kcap_rect,
                        4.0,
                        Stroke::new(1.0, p.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().text(
                        kcap_rect.center(),
                        Align2::CENTER_CENTER,
                        "Ctrl+K",
                        egui::FontId::new(9.8, egui::FontFamily::Monospace),
                        p.text_muted,
                    );
                }
                if jresp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    self.palette_open = true;
                    self.palette_query.clear();
                    self.palette_selected = 0;
                    self.palette_focus_req = true;
                }

                // Provider / Model pill button.
                let model_label = format!(
                    "{} · {}",
                    self.session.provider_label,
                    seadive_session::ellipsize(&self.session.model, 24)
                );
                if button(
                    ui,
                    p,
                    &model_label,
                    Some(Icon::Cpu),
                    BtnVariant::Secondary,
                    26.0,
                )
                .on_hover_text("Providers & Models (F9 / Ctrl+P)")
                .clicked()
                {
                    self.switch_tab(AppTab::Providers);
                }

                // In `right_to_left` layout, items added after the model pill appear to its LEFT.
                if let Some(ready_ver) = self.update_ready_version.as_deref()
                    && button(
                        ui,
                        p,
                        "Restart App",
                        Some(Icon::Refresh),
                        BtnVariant::Primary,
                        26.0,
                    )
                    .on_hover_text(format!("Restart Seadive to apply update v{ready_ver}"))
                    .clicked()
                {
                    self.restart_requested = true;
                }
            });
        });
    }

    fn handle_console_actions(&mut self, actions: Vec<ConsoleAction>) {
        for act in actions {
            match act {
                ConsoleAction::SubmitCommand => self.submit_command_or_steer(),
                ConsoleAction::CycleApprovalMode => {
                    let next = self.session.cycle_approval_mode();
                    self.toasts
                        .push(ToastKind::Info, format!("Approval mode: {}", next.label()));
                }
                ConsoleAction::ToggleVision => {
                    let on = self.session.toggle_vision();
                    self.toasts.push(
                        ToastKind::Info,
                        if on {
                            "Vision capture enabled"
                        } else {
                            "Vision capture disabled"
                        },
                    );
                }
                ConsoleAction::ToggleSom(on) => {
                    self.session.som_enabled = on;
                }
                ConsoleAction::TogglePtt => {
                    toggle_voice_capture(&self.rt, &mut self.session, self.ev_tx.clone());
                }
                ConsoleAction::ToggleHandsFree => {
                    toggle_hands_free_mode(&self.rt, &mut self.session, self.ev_tx.clone());
                }
                ConsoleAction::PrepareStt => {
                    prepare_moonshine_model(&self.rt, &mut self.session, self.ev_tx.clone());
                }
                ConsoleAction::ClearOverlay => {
                    self.session.clear_overlay();
                    self.session.push_log("Screen overlay cleared.");
                }
                ConsoleAction::TogglePause => {
                    if self
                        .session
                        .toggle_task_pause("Paused task.", "Resumed paused task.")
                        .is_some()
                    {
                        self.steering_paused = false;
                    }
                }
                ConsoleAction::StopTask => {
                    self.session
                        .cancel_active_task("Cancellation requested by user.");
                    self.steering_paused = false;
                }
                ConsoleAction::OpenProviders => self.switch_tab(AppTab::Providers),
                ConsoleAction::OpenHistoryTask(id) => {
                    self.switch_tab(AppTab::History);
                    self.load_task_detail(id);
                }
                ConsoleAction::ClearTimeline => {
                    self.timeline.clear();
                    self.expanded_timeline.clear();
                }
                ConsoleAction::ToggleRawLogs => {
                    self.prefs.show_raw_logs = !self.prefs.show_raw_logs;
                    self.persist_prefs();
                }
            }
        }
    }

    fn handle_provider_actions(&mut self, actions: Vec<ProvidersAction>) {
        for act in actions {
            match act {
                ProvidersAction::Refresh => self.refresh_providers(),
                ProvidersAction::OpenCustomDraft => {
                    self.custom_draft = Some(CustomProviderDraft::default());
                }
                ProvidersAction::CancelCustomDraft => self.custom_draft = None,
                ProvidersAction::SaveCustomProvider => {
                    if let Some(mut draft) = self.custom_draft.take() {
                        match self.session.add_custom_provider(
                            &draft.name,
                            &draft.base_url,
                            None,
                            (!draft.api_key.trim().is_empty()).then_some(draft.api_key.as_str()),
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
                                self.refresh_providers();
                                self.toasts.push(
                                    ToastKind::Success,
                                    format!("Saved custom provider '{}'", target.name),
                                );
                                self.open_models_for(target);
                            }
                            Err(err) => {
                                draft.error = Some(err.to_string());
                                self.custom_draft = Some(draft);
                            }
                        }
                    }
                }
                ProvidersAction::CancelApiKey => self.api_key_draft = None,
                ProvidersAction::AddApiKey => {
                    if let Some(mut draft) = self.api_key_draft.take() {
                        let name_opt =
                            (!draft.name.trim().is_empty()).then_some(draft.name.as_str());
                        match self.session.add_api_key(
                            &self.rt,
                            &draft.target.credential_target,
                            name_opt,
                            &draft.input,
                        ) {
                            Ok(meta) => {
                                self.refresh_providers();
                                self.toasts.push(
                                    ToastKind::Success,
                                    format!("Added key '{}' for {}", meta.name, draft.target.name),
                                );
                                draft.name.clear();
                                draft.input.clear();
                                draft.error = None;
                                if draft.open_models_after {
                                    let target = draft.target;
                                    self.open_models_for(target);
                                } else {
                                    self.api_key_draft = Some(draft);
                                }
                            }
                            Err(err) => {
                                draft.error = Some(err.to_string());
                                self.api_key_draft = Some(draft);
                            }
                        }
                    }
                }
                ProvidersAction::CommitRenameKey {
                    credential_target,
                    key_id,
                    new_name,
                } => match self
                    .session
                    .rename_api_key(&credential_target, key_id, &new_name)
                {
                    Ok(()) => {
                        self.refresh_providers();
                        self.toasts
                            .push(ToastKind::Info, format!("Renamed key to '{new_name}'"));
                    }
                    Err(err) => {
                        self.toasts
                            .push(ToastKind::Error, format!("Rename failed: {err}"));
                    }
                },
                ProvidersAction::ToggleKeyEnabled {
                    credential_target,
                    key_id,
                    enabled,
                } => match self.session.set_api_key_enabled(
                    &self.rt,
                    &credential_target,
                    key_id,
                    enabled,
                ) {
                    Ok(()) => {
                        self.refresh_providers();
                    }
                    Err(KeyStoreError::LastEnabledKey) => {
                        self.last_enabled_key_modal = true;
                    }
                    Err(err) => {
                        self.toasts
                            .push(ToastKind::Error, format!("Toggle failed: {err}"));
                    }
                },
                ProvidersAction::MoveKey {
                    credential_target,
                    key_id,
                    delta,
                } => match self
                    .session
                    .move_api_key(&self.rt, &credential_target, key_id, delta)
                {
                    Ok(()) => {
                        self.refresh_providers();
                    }
                    Err(err) => {
                        self.toasts
                            .push(ToastKind::Error, format!("Reorder failed: {err}"));
                    }
                },
                ProvidersAction::DeleteKey {
                    credential_target,
                    key_id,
                } => match self
                    .session
                    .delete_api_key(&self.rt, &credential_target, key_id)
                {
                    Ok(()) => {
                        self.refresh_providers();
                        self.toasts.push(ToastKind::Info, "Deleted API key");
                    }
                    Err(err) => {
                        self.toasts
                            .push(ToastKind::Error, format!("Delete failed: {err}"));
                    }
                },
                ProvidersAction::OpenModels(target) | ProvidersAction::RefreshModels(target) => {
                    self.open_models_for(target);
                }
                ProvidersAction::CloseModels => self.models_panel = None,
                ProvidersAction::ActivateModel(target, model_id) => {
                    match self
                        .session
                        .activate_provider_and_model(&self.rt, &target, &model_id)
                    {
                        Ok(()) => {
                            self.refresh_providers();
                            self.refresh_diagnostics();
                            self.models_panel = None;
                            self.toasts.push(
                                ToastKind::Success,
                                format!("Switched to {} · {model_id}", target.name),
                            );
                        }
                        Err(err) => {
                            if let Some(panel) = self.models_panel.as_mut() {
                                panel.error = Some(err.to_string());
                            }
                            self.toasts
                                .push(ToastKind::Error, format!("Activation failed: {err}"));
                        }
                    }
                }
                ProvidersAction::OpenKeyDraft(target, open_models_after) => {
                    self.api_key_draft = Some(ApiKeyDraft {
                        target,
                        name: String::new(),
                        input: String::new(),
                        open_models_after,
                        rename_key_id: None,
                        rename_input: String::new(),
                        confirm_delete_id: None,
                        error: None,
                    });
                }
                ProvidersAction::DeleteCustom(name) => {
                    match self.session.remove_custom_provider(&self.rt, &name) {
                        Ok(removed) => {
                            self.refresh_providers();
                            self.refresh_diagnostics();
                            self.toasts.push(
                                ToastKind::Info,
                                format!("Removed custom provider '{}'", removed.name),
                            );
                        }
                        Err(err) => {
                            self.toasts
                                .push(ToastKind::Error, format!("Remove failed: {err}"));
                        }
                    }
                }
            }
        }
    }

    fn handle_settings_actions(&mut self, actions: Vec<SettingsAction>) {
        for act in actions {
            match act {
                SettingsAction::PrefsChanged => {
                    self.persist_prefs();
                    self.motion.reduced = self.prefs.motion_mode.is_reduced(self.system_reduced);
                }
                SettingsAction::SetApprovalMode(mode) => {
                    self.session.set_approval_mode(mode);
                    self.session
                        .push_log(format!("Mode switched to {}", mode.label()));
                    self.toasts
                        .push(ToastKind::Info, format!("Approval mode: {}", mode.label()));
                }
                SettingsAction::SetThinkingMode(mode) => {
                    self.session.set_thinking_mode(&self.rt, mode);
                    self.refresh_diagnostics();
                    self.toasts
                        .push(ToastKind::Info, format!("Thinking mode: {}", mode.label()));
                }
                SettingsAction::SetAutoCheckUpdates(enabled) => {
                    self.session.set_auto_check_updates(enabled);
                    self.toasts.push(
                        ToastKind::Info,
                        if enabled {
                            "Auto update checks enabled"
                        } else {
                            "Auto update checks disabled"
                        },
                    );
                }
                SettingsAction::CheckUpdates => self.check_for_updates(false),
                SettingsAction::InstallUpdate => self.install_pending_update(),
                SettingsAction::RestartApp => {
                    self.restart_requested = true;
                }
                SettingsAction::ToggleVision => {
                    let on = self.session.toggle_vision();
                    self.toasts.push(
                        ToastKind::Info,
                        if on {
                            "Vision capture enabled"
                        } else {
                            "Vision capture disabled"
                        },
                    );
                }
                SettingsAction::ToggleSom(on) => {
                    self.session.som_enabled = on;
                }
                SettingsAction::SaveRuntimeConfig => {
                    let Some(path) = self.session.config_path.clone() else {
                        self.toasts
                            .push(ToastKind::Warning, "No config.toml path configured");
                        continue;
                    };
                    let mut next = self.session.active_config.clone();
                    next.intelligence.timeout_ms = self.config_draft.timeout_ms;
                    next.intelligence.max_retries = self.config_draft.max_retries;
                    next.logging.level = self.config_draft.log_level;
                    match save_config(&path, &next) {
                        Ok(()) => {
                            self.session.active_config = next;
                            self.session.rebuild_shared_provider(Some(&self.rt));
                            self.config_draft.dirty = false;
                            self.refresh_diagnostics();
                            self.toasts
                                .push(ToastKind::Success, "Saved runtime settings to config.toml");
                        }
                        Err(err) => {
                            self.toasts
                                .push(ToastKind::Error, format!("Save failed: {err}"));
                        }
                    }
                }
                SettingsAction::PrepareStt => {
                    prepare_moonshine_model(&self.rt, &mut self.session, self.ev_tx.clone());
                }
                SettingsAction::DownloadIconDetect => {
                    if !self.icon_downloading {
                        self.icon_downloading = true;
                        let dest = resolve_icon_detect_model_path(
                            self.session.active_config.paths.data_dir.as_deref(),
                        );
                        let tx = self.extra_tx.clone();
                        self.rt.spawn(async move {
                            let res = download_icon_detect_model(&dest, &CancelToken::new())
                                .await
                                .map_err(|e| e.to_string());
                            let _ = tx.send(ExtraEvent::IconDetectFinished(res));
                        });
                    }
                }
                SettingsAction::RunBenchmark => self.run_benchmark(),
                SettingsAction::RefreshDiagnostics => self.refresh_diagnostics(),
                SettingsAction::OpenOnboarding => self.open_onboarding(),
            }
        }
    }
}

impl eframe::App for SeadiveGuiApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.mica_active {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            let p = ColorPalette::blend(self.motion.theme_dark.value());
            p.bg_window.to_normalized_gamma_f32()
        }
    }

    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Drain background/notch events even while minimized or occluded (eframe skips `ui()`).
        self.drain_events();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_shortcuts(&ctx);

        // Low-frequency OS preference & metrics refresh (never polls every frame).
        if self.last_metrics.elapsed() >= Duration::from_secs(2) {
            self.session.refresh_system_metrics();
            self.last_metrics = Instant::now();
        }
        if self.last_system_poll.elapsed() >= Duration::from_secs(4) {
            self.system_dark = system_uses_dark_mode();
            self.system_reduced = system_prefers_reduced_motion();
            self.last_system_poll = Instant::now();
        }

        // Update settling motion targets.
        let target_dark = self.prefs.theme_mode.resolves_dark(self.system_dark);
        let reduced = self.prefs.motion_mode.is_reduced(self.system_reduced);
        self.motion.reduced = reduced;
        self.motion.theme_dark.set_target(
            if target_dark { 1.0 } else { 0.0 },
            DUR_THEME_S,
            reduced,
        );
        self.motion
            .nav_pill_index
            .set_target(self.tab.index() as f32, DUR_PANEL_S, reduced);
        self.motion.approval_modal.set_target(
            if self.session.pending_approval.is_some() {
                1.0
            } else {
                0.0
            },
            if self.session.pending_approval.is_some() {
                DUR_MODAL_IN_S
            } else {
                DUR_MODAL_OUT_S
            },
            reduced,
        );
        self.motion.palette_modal.set_target(
            if self.palette_open { 1.0 } else { 0.0 },
            if self.palette_open {
                DUR_MODAL_IN_S
            } else {
                DUR_MODAL_OUT_S
            },
            reduced,
        );

        // Auto-collapse sidebar only on compact viewports without clobbering user pref.
        let effective_collapsed = self.prefs.sidebar_collapsed
            || ctx.content_rect().width() < COMPACT_BREAKPOINT_W - 100.0;
        let target_sidebar_w = if effective_collapsed {
            SIDEBAR_COLLAPSED_W
        } else {
            SIDEBAR_EXPANDED_W
        };
        self.motion
            .sidebar_width
            .set_target(target_sidebar_w, DUR_PANEL_S, reduced);

        let stage_kind = classify_stage(&self.session.stage, self.session.recording.is_some());
        let is_focused = ctx.input(|i| i.focused);
        let hands_free_idle_or_muted =
            self.session.stage == "HANDS-FREE (MUTED)" || self.session.stage == "HANDS-FREE (EN)";
        let wants_pulse = !hands_free_idle_or_muted
            && (beacon_needs_animation(stage_kind) || self.session.pending_approval.is_some());
        let active_pulse = is_focused && wants_pulse;

        let motion_busy = self.motion.step(active_pulse);
        let theme_val = self.motion.theme_dark.value();
        let p = ColorPalette::blend(theme_val);
        if self
            .last_theme_dark
            .is_none_or(|prev| (prev - theme_val).abs() > 1e-4)
        {
            apply_palette(&ctx, &p);
            self.last_theme_dark = Some(theme_val);
        }
        self.sync_dwm_chrome(target_dark);

        let sidebar_fill = if self.mica_active {
            with_alpha(p.bg_sidebar, if p.is_dark { 205 } else { 218 })
        } else {
            p.bg_sidebar
        };
        let header_fill = if self.mica_active {
            with_alpha(p.bg_window, if p.is_dark { 210 } else { 222 })
        } else {
            p.bg_window
        };

        egui::Panel::left("seadive_nav_rail")
            .resizable(false)
            .exact_size(self.motion.sidebar_width.value())
            .frame(
                egui::Frame::new()
                    .fill(sidebar_fill)
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(10, 10)),
            )
            .show(ui, |ui| {
                self.render_sidebar(ui, &p, effective_collapsed);
                // Vertical hairline right separator.
                let r = ui.max_rect();
                ui.painter().line_segment(
                    [
                        pos2(r.right() + 10.0, r.top() - 10.0),
                        pos2(r.right() + 10.0, r.bottom() + 10.0),
                    ],
                    Stroke::new(1.0, p.border_subtle),
                );
            });

        egui::Panel::top("seadive_header_bar")
            .frame(
                egui::Frame::new()
                    .fill(header_fill)
                    .stroke(Stroke::NONE)
                    .inner_margin(Margin::symmetric(SPACE_6 as i8, 10)),
            )
            .show(ui, |ui| {
                self.render_header(ui, &p);
                let r = ui.max_rect();
                ui.painter().line_segment(
                    [
                        pos2(r.left() - SPACE_6, r.bottom() + 10.0),
                        pos2(r.right() + SPACE_6, r.bottom() + 10.0),
                    ],
                    Stroke::new(1.0, p.border_subtle),
                );
            });

        let canvas_pad = if ctx.content_rect().width() < COMPACT_BREAKPOINT_W {
            SPACE_4
        } else {
            SPACE_6
        };
        let view_t = self.motion.view_transition.value();
        let view_offset_y = if reduced { 0.0 } else { (1.0 - view_t) * 6.0 };

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg_canvas)
                    .inner_margin(Margin::symmetric(canvas_pad as i8, SPACE_4 as i8)),
            )
            .show(ui, |ui| {
                ui.set_opacity(view_t.clamp(0.15, 1.0));
                if view_offset_y > 0.05 {
                    ui.add_space(view_offset_y);
                }
                match self.tab {
                    AppTab::Console => {
                        let actions = console::render(
                            ui,
                            &p,
                            &mut self.session,
                            &self.timeline,
                            &mut self.expanded_timeline,
                            &self.recent_home_tasks,
                            &mut self.input_focus_requested,
                            &mut self.steering_paused,
                            self.prefs.show_raw_logs,
                            self.motion.pulse_clock_s(),
                            reduced,
                            &mut self.motion,
                        );
                        self.handle_console_actions(actions);
                    }
                    AppTab::History => {
                        if !self.history_loaded {
                            self.refresh_history();
                        }
                        let actions = history::render(
                            ui,
                            &p,
                            &self.history_tasks,
                            self.history_detail.as_ref(),
                            self.history_selected_id,
                            self.history_error.as_deref(),
                            &mut self.history_query,
                            &mut self.history_filter,
                            &mut self.history_expanded_actions,
                        );
                        for act in actions {
                            match act {
                                HistoryAction::Refresh => self.refresh_history(),
                                HistoryAction::SelectTask(id) => self.load_task_detail(id),
                                HistoryAction::ClearFilter => {
                                    self.history_query.clear();
                                    self.history_filter = HistoryFilter::All;
                                }
                            }
                        }
                    }
                    AppTab::Workflows => {
                        if !self.workflows_loaded {
                            self.refresh_workflows();
                        }
                        let actions = workflows::render(
                            ui,
                            &p,
                            &self.workflows,
                            self.selected_workflow.as_deref(),
                            self.workflows_error.as_deref(),
                            &mut self.workflows_query,
                            &mut self.workflow_confirm_delete,
                        );
                        for act in actions {
                            match act {
                                WorkflowAction::Refresh => self.refresh_workflows(),
                                WorkflowAction::Select(name) => {
                                    self.selected_workflow = Some(name);
                                }
                                WorkflowAction::Replay(name) => {
                                    self.timeline
                                        .push_command(&format!("Replay workflow: {name}"));
                                    self.session.start_workflow_replay(
                                        &self.rt,
                                        &name,
                                        self.ev_tx.clone(),
                                    );
                                    self.switch_tab(AppTab::Console);
                                }
                                WorkflowAction::Delete(name) => {
                                    if let Ok(store) = self.shared_memory_store() {
                                        match store.delete_workflow(&name) {
                                            Ok(()) => {
                                                self.selected_workflow = None;
                                                self.refresh_workflows();
                                                self.toasts.push(
                                                    ToastKind::Info,
                                                    format!("Deleted workflow '{name}'"),
                                                );
                                            }
                                            Err(err) => {
                                                self.workflows_error = Some(err.to_string());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    AppTab::Providers => {
                        let actions = providers::render(
                            ui,
                            &p,
                            &self.provider_summaries,
                            &self.session.provider_label,
                            &self.session.model,
                            &self.session.base_url,
                            self.session.credential_present,
                            self.session.auth_optional,
                            &mut self.custom_draft,
                            &mut self.api_key_draft,
                            &mut self.models_panel,
                            &mut self.provider_confirm_remove,
                        );
                        self.handle_provider_actions(actions);
                    }
                    AppTab::Settings => {
                        let actions = settings::render(
                            ui,
                            &p,
                            &mut self.prefs,
                            self.system_dark,
                            self.system_reduced,
                            self.session.approval_mode,
                            self.session.active_config.intelligence.thinking_mode,
                            self.session.vision_enabled,
                            self.session.som_enabled,
                            self.session.cdp_port,
                            &mut self.config_draft,
                            &self.doctor_report,
                            &self.voice_status,
                            &self.vision_status,
                            self.icon_downloading,
                            self.icon_status_msg.as_deref(),
                            self.session.downloading_stt,
                            self.stt_status_msg.as_deref(),
                            self.benchmark_running,
                            self.benchmark_result.as_ref(),
                            settings::UpdateUiState {
                                auto_check: self
                                    .session
                                    .active_config
                                    .preferences
                                    .auto_check_updates,
                                checking: self.update_checking,
                                installing: self.update_installing,
                                available: self.update_available.as_ref(),
                                ready_version: self.update_ready_version.as_deref(),
                                status_msg: self.update_status_msg.as_deref(),
                            },
                            &self.session.memory_label,
                            self.session.mic_devices,
                            self.renderer_label,
                        );
                        self.handle_settings_actions(actions);
                    }
                }
            });

        // Modals & floating toast stack.
        if let Some(pending) = &self.session.pending_approval
            && let Some(approve) = render_approval_modal(
                &ctx,
                &p,
                pending,
                self.motion.approval_modal.value(),
                self.motion.pulse_clock_s(),
                reduced,
            )
        {
            let _ = self
                .session
                .respond_approval(approve, "denied by user in desktop GUI");
            self.toasts.push(
                if approve {
                    ToastKind::Info
                } else {
                    ToastKind::Warning
                },
                if approve {
                    "Action approved"
                } else {
                    "Action denied"
                },
            );
        }

        let (picked_cmd, close_palette) = render_command_palette(
            &ctx,
            &p,
            self.palette_open,
            self.motion.palette_modal.value(),
            &mut self.palette_query,
            &mut self.palette_selected,
            &mut self.palette_focus_req,
            reduced,
        );
        if close_palette {
            self.palette_open = false;
        }
        if let Some(cmd) = picked_cmd {
            self.execute_palette_command(cmd);
        }

        if let Some(ob) = self.onboarding.as_mut() {
            let ob_actions = render_onboarding_modal(
                &ctx,
                &p,
                ob,
                &self.provider_summaries,
                self.prefs.theme_mode,
                self.session.approval_mode,
                &self.session.provider_label,
                &self.session.model,
                self.session.credential_present,
                self.session.auth_optional,
                &self.voice_status,
                &self.vision_status,
                self.session.downloading_stt,
                self.icon_downloading,
            );
            self.handle_onboarding_actions(ob_actions);
        }

        if self.last_enabled_key_modal && providers::render_last_enabled_key_modal(&ctx, &p) {
            self.last_enabled_key_modal = false;
        }

        let toast_busy = self.toasts.render(&ctx, &p, reduced);

        if self.restart_requested {
            self.restart_requested = false;
            match spawn_restarted_app(&[]) {
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(err) => {
                    self.toasts
                        .push(ToastKind::Error, format!("Restart failed: {err}"));
                }
            }
        }

        // Zero-idle repaint scheduling: wake at ~60 FPS only for active focused animations,
        // 10 Hz for recording timer ticks, and 4 Hz while unfocused during active tasks.
        if motion_busy || toast_busy {
            ctx.request_repaint_after(MotionEngine::frame_interval());
        } else if self.session.recording.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if wants_pulse {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.session.shutdown();
    }
}
