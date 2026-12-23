use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender, SyncSender};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use seadive_agent::{
    AgentEvent, AgentEventSink, AgentLoopConfig, DesktopExecutor, DesktopLoopObserver,
    LazyWindowsUiOverlaySink, Orchestrator, UiOverlaySink, default_chrome_profile_dir,
    live_precondition_context,
};
use seadive_core::{
    ActionStep, AppConfig, CustomProviderProfile, TaskId, TaskState, ThinkingMode,
    is_loopback_provider_url, save_config,
};
use seadive_intelligence::{
    ListedModel, LocalMoonshineStt, OpenAiProvider, SteeringCommand, missing_moonshine_model_files,
    parse_steering_command, recommended_cpu_threads, resolve_moonshine_model_dir,
    resolve_silero_vad_model_path,
};
use seadive_memory::{MemoryStore, default_database_path};
use seadive_runtime::{CancelToken, TaskControl};
use seadive_safety::{ApprovalDecision, ApprovalHandler, ApprovalMode, PolicyApprovalHandler};
use seadive_windows::{
    EscAbortGuard, MicRecorder, NotchAction, NotchHandle, NotchSnapshot, NotchStatus,
    OverlayAction, OverlayActions, OverlayCue, OverlayIntent, active_window,
    current_process_resources, hide_agent_cursor, microphone_device_count, shutdown_agent_cursor,
};

use crate::diagnostics::{format_user_error, persist_task_execution_with_telemetry};
use crate::key_store::{
    KeyStoreError, ProviderKeyMeta, add_provider_key, delete_provider_key, move_provider_key,
    rename_provider_key, resolve_keys_path, set_provider_key_enabled,
};
use crate::providers::{
    EnvCredResolver, ProviderTarget, active_provider_display_name,
    add_custom_provider_in_config_at, fetch_models_for_target_at,
    remove_custom_provider_in_config_at, resolve_keys_for_provider_at, store_credential_at,
    switch_provider_in_config,
};
use crate::voice::{HandsFreeRuntime, PushToTalkStream, drop_hands_free_async};

/// Maximum retained activity log lines in [`SessionState::logs`].
pub const MAX_LOG_LINES: usize = 200;

/// Pending interactive confirmation modal payload from the agent safety engine.
pub struct PendingApproval {
    pub step: ActionStep,
    pub fingerprint: String,
    pub responder: SyncSender<ApprovalDecision>,
}

/// UI-agnostic notifications streamed back from background audio, provider, and task workers.
pub enum SessionEvent {
    VoiceTranscript {
        text: String,
        audio_duration_ms: u64,
        inference_ms: u64,
        load_ms: Option<u64>,
        hands_free_gen: Option<u64>,
    },
    VoiceSilence {
        audio_duration_ms: u64,
        inference_ms: u64,
        load_ms: Option<u64>,
        hands_free_gen: Option<u64>,
    },
    VoiceSttLoaded(Arc<LocalMoonshineStt>),
    VoiceModelReady(PathBuf),
    VoiceError {
        error: String,
        hands_free_gen: Option<u64>,
    },
    Agent(AgentEvent),
    HandsFreeSpeechStarted {
        generation: u64,
    },
    HandsFreeStarted {
        generation: u64,
        runtime: Box<HandsFreeRuntime>,
    },
    Notch(NotchAction),
    Overlay(OverlayAction),
    ApprovalNeeded {
        step: Box<ActionStep>,
        fingerprint: String,
        responder: SyncSender<ApprovalDecision>,
    },
    TaskFinished {
        final_state: TaskState,
        turns_executed: usize,
        summary: String,
        error: Option<String>,
    },
    RuntimeWarmed {
        observer: Option<Arc<DesktopLoopObserver>>,
        executor: Option<Arc<DesktopExecutor>>,
        user_paths_hint: Option<String>,
        memory: Option<Arc<MemoryStore>>,
        warnings: Vec<String>,
    },
    ProviderModelsLoaded {
        request_id: u64,
        models: Result<Vec<ListedModel>, String>,
    },
}

#[derive(Clone)]
struct SinkBridge {
    tx: Sender<SessionEvent>,
    telemetry: Arc<std::sync::Mutex<seadive_memory::TaskTelemetryRecord>>,
}

impl AgentEventSink for SinkBridge {
    fn on_event(&self, event: AgentEvent) {
        if let AgentEvent::TurnTelemetry {
            observe_ms,
            som_ms,
            encode_ms,
            usage,
            ..
        } = &event
            && let Ok(mut t) = self.telemetry.lock()
        {
            t.prompt_tokens = t.prompt_tokens.saturating_add(usage.prompt_tokens);
            t.cached_tokens = t.cached_tokens.saturating_add(usage.cached_tokens);
            t.completion_tokens = t.completion_tokens.saturating_add(usage.completion_tokens);
            t.reasoning_tokens = t.reasoning_tokens.saturating_add(usage.reasoning_tokens);
            t.total_llm_ms = t.total_llm_ms.saturating_add(usage.total_ms);
            t.total_observe_ms = t.total_observe_ms.saturating_add(*observe_ms);
            t.total_som_ms = t.total_som_ms.saturating_add(*som_ms);
            t.total_encode_ms = t.total_encode_ms.saturating_add(*encode_ms);
            t.total_wire_bytes = t.total_wire_bytes.saturating_add(usage.wire_bytes as u64);
            t.total_image_bytes = t.total_image_bytes.saturating_add(usage.image_bytes as u64);
        }
        let _ = self.tx.send(SessionEvent::Agent(event));
    }
}

struct ChannelApprovalHandler {
    tx: Sender<SessionEvent>,
}

impl ApprovalHandler for ChannelApprovalHandler {
    fn decide(&self, step: &ActionStep, fingerprint: &str) -> ApprovalDecision {
        self.decide_cancellable(step, fingerprint, &CancelToken::new())
    }

    fn decide_cancellable(
        &self,
        step: &ActionStep,
        fingerprint: &str,
        cancel: &CancelToken,
    ) -> ApprovalDecision {
        if cancel.is_cancelled() {
            return ApprovalDecision::Deny {
                reason: "task cancelled before approval".to_string(),
            };
        }
        let (resp_tx, resp_rx) = mpsc::sync_channel(1);
        if self
            .tx
            .send(SessionEvent::ApprovalNeeded {
                step: Box::new(step.clone()),
                fingerprint: fingerprint.to_string(),
                responder: resp_tx,
            })
            .is_err()
        {
            return ApprovalDecision::Deny {
                reason: "interactive UI unavailable".to_string(),
            };
        }
        tokio::task::block_in_place(|| {
            loop {
                if cancel.is_cancelled() {
                    return ApprovalDecision::Deny {
                        reason: "task cancelled while awaiting approval".to_string(),
                    };
                }
                match resp_rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(decision) => return decision,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return ApprovalDecision::Deny {
                            reason: "approval dialog dismissed".to_string(),
                        };
                    }
                }
            }
        })
    }
}

/// Shared UI-agnostic runtime state and controller for Seadive TUI and Desktop GUI frontends.
pub struct SessionState {
    pub version: String,
    pub provider_label: String,
    pub model: String,
    pub base_url: String,
    pub credential_present: bool,
    pub auth_optional: bool,
    pub active_config: AppConfig,
    pub config_path: Option<PathBuf>,
    pub env_keys: HashMap<String, String>,
    pub provider_fetch_seq: u64,
    provider_fetch_cancel: Option<CancelToken>,
    pub mic_devices: u32,
    pub vision_enabled: bool,
    pub vision_flag: Arc<AtomicBool>,
    pub som_enabled: bool,
    pub approval_mode: ApprovalMode,
    pub cdp_port: u16,
    pub max_turns: usize,
    pub stage: String,
    pub turn_label: String,
    pub active_window_label: String,
    pub browser_url: String,
    pub model_latency_ms: Option<u64>,
    pub memory_label: String,
    pub input: String,
    pub command_history: Vec<String>,
    pub history_cursor: Option<usize>,
    pub logs: VecDeque<String>,
    pub recording: Option<MicRecorder>,
    pub(crate) recording_stream: Option<PushToTalkStream>,
    pub recording_started: Option<Instant>,
    pub transcribing: bool,
    pub stt_loading: bool,
    pub stt_cancel: Option<CancelToken>,
    pub stt_model_dir: PathBuf,
    pub stt_ready: bool,
    pub stt_threads: usize,
    pub local_stt: Option<Arc<LocalMoonshineStt>>,
    pub last_voice_activity: Instant,
    pub hw_profile: crate::hw_profile::HardwareProfile,
    pub downloading_stt: bool,
    pub(crate) shared_provider: Option<Arc<OpenAiProvider>>,
    pub(crate) warm_provider_slot: Arc<RwLock<Option<Arc<OpenAiProvider>>>>,
    pub shared_observer: Option<Arc<DesktopLoopObserver>>,
    pub shared_executor: Option<Arc<DesktopExecutor>>,
    pub shared_user_paths_hint: Option<String>,
    pub shared_memory: Option<Arc<MemoryStore>>,
    pub running_cancel: Option<CancelToken>,
    pub running_control: Option<TaskControl>,
    pub hands_free_enabled: bool,
    pub hands_free_muted: bool,
    pub hands_free_paused: bool,
    pub voice_auto_paused: bool,
    pub hands_free_gen: u64,
    pub hands_free_cancel: Option<CancelToken>,
    pub hands_free_audio_level: Arc<AtomicU32>,
    pub hands_free_runtime: Option<HandsFreeRuntime>,
    pub hands_free_notch: Option<NotchHandle>,
    pub notch_text: String,
    pub notch_status: NotchStatus,
    pub last_turn_display_text: Option<String>,
    /// True after a mid-flight context steer is queued until the loop emits `AgentEvent::Steered`.
    pub pending_steer_ack: bool,
    pub vad_model_path: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub pending_approval: Option<PendingApproval>,
    pending_approval_slot: Arc<Mutex<Option<SyncSender<ApprovalDecision>>>>,
    pub active_overlay: Option<Arc<LazyWindowsUiOverlaySink>>,
    pub sticky_overlay_active: bool,
    pub task_counter: u64,
}

impl SessionState {
    /// Initializes interactive session state cleanly from resolved [`AppConfig`].
    /// API keys are strictly sandboxed to `keys.dpapi`; `_env_api_key` is ignored.
    #[must_use]
    pub fn new(
        config: &AppConfig,
        _env_api_key: Option<&str>,
        cdp_port: u16,
        max_turns: usize,
        vision: bool,
        approval_mode: ApprovalMode,
    ) -> Self {
        Self::new_with_runtime_env(
            config,
            None,
            HashMap::new(),
            cdp_port,
            max_turns,
            vision,
            approval_mode,
        )
    }

    /// Initializes shared session state with the resolved `config_path` and `env_keys` so
    /// DPAPI key resolution and [`OpenAiProvider`] construction happen exactly once.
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
        let keys_path = resolve_keys_path(config_path.as_deref());
        let credential_present = !resolve_keys_for_provider_at(
            keys_path.as_deref(),
            &env_keys,
            &config.intelligence.base_url,
            config.intelligence.preset.as_deref(),
            &config.intelligence.credential_target,
        )
        .is_empty();
        let auth_optional = config.intelligence.auth_optional
            || is_loopback_provider_url(&config.intelligence.base_url);
        let mic_devices = microphone_device_count();
        let stt_model_dir = resolve_moonshine_model_dir(config.paths.data_dir.as_deref());
        let stt_ready = missing_moonshine_model_files(&stt_model_dir).is_empty();
        let stt_threads = recommended_cpu_threads();
        let vad_model_path = resolve_silero_vad_model_path(config.paths.data_dir.as_deref());
        let hw_profile = crate::hw_profile::load_hw_profile(
            crate::hw_profile::default_hw_profile_path().as_deref(),
        )
        .unwrap_or_else(crate::hw_profile::HardwareProfile::from_host_basics);
        let shared_provider = OpenAiProvider::new(
            config.intelligence.clone(),
            Arc::new(EnvCredResolver::new_with_config_path(
                &config.intelligence,
                env_keys.clone(),
                config_path.as_deref(),
            )),
        )
        .ok()
        .map(|p| {
            p.set_vision_enabled(vision);
            Arc::new(p)
        });
        let warm_provider_slot = Arc::new(RwLock::new(shared_provider.clone()));

        let mut state = Self {
            version: env!("CARGO_PKG_VERSION").to_string(),
            provider_label: active_provider_display_name(&config.intelligence),
            model: config.intelligence.model.clone(),
            base_url: config.intelligence.base_url.clone(),
            credential_present,
            auth_optional,
            active_config: config.clone(),
            config_path,
            env_keys,
            provider_fetch_seq: 0,
            provider_fetch_cancel: None,
            mic_devices,
            vision_enabled: vision,
            vision_flag: Arc::new(AtomicBool::new(vision)),
            som_enabled: true,
            approval_mode,
            cdp_port,
            max_turns,
            stage: "IDLE".to_string(),
            turn_label: format_turn_label(0, max_turns),
            active_window_label: "<observing>".to_string(),
            browser_url: "<none>".to_string(),
            model_latency_ms: None,
            memory_label: "0.0 MiB".to_string(),
            input: String::new(),
            command_history: Vec::new(),
            history_cursor: None,
            logs: VecDeque::with_capacity(MAX_LOG_LINES),
            recording: None,
            recording_stream: None,
            recording_started: None,
            transcribing: false,
            stt_loading: false,
            stt_cancel: None,
            stt_model_dir: stt_model_dir.clone(),
            stt_ready,
            stt_threads,
            local_stt: None,
            last_voice_activity: Instant::now(),
            hw_profile,
            downloading_stt: false,
            shared_provider,
            warm_provider_slot,
            shared_observer: None,
            shared_executor: None,
            shared_user_paths_hint: None,
            shared_memory: None,
            running_cancel: None,
            running_control: None,
            hands_free_enabled: false,
            hands_free_muted: false,
            hands_free_paused: false,
            voice_auto_paused: false,
            hands_free_gen: 0,
            hands_free_cancel: None,
            hands_free_audio_level: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            hands_free_runtime: None,
            hands_free_notch: None,
            notch_text: String::new(),
            notch_status: NotchStatus::Listening,
            last_turn_display_text: None,
            pending_steer_ack: false,
            vad_model_path,
            data_dir: config.paths.data_dir.clone(),
            pending_approval: None,
            pending_approval_slot: Arc::new(Mutex::new(None)),
            active_overlay: None,
            sticky_overlay_active: false,
            task_counter: 0,
        };
        state.push_log(format!(
            "Ready: Provider={} ({}) | Key={} | Mic={} | Mode={}",
            state.provider_label,
            state.model,
            if state.credential_present {
                "OK"
            } else if state.auth_optional {
                "LOCAL/OPT"
            } else {
                "MISSING"
            },
            state.mic_devices,
            state.approval_mode.label()
        ));
        if !state.credential_present && !state.auth_optional {
            state.push_log(
                "No API key configured — press [F9] (or Ctrl+P / Providers tab) to choose a provider, browse models, and set your key.",
            );
        }
        state.push_log(format!(
            "Voice STT: Moonshine Medium CPU ({} threads) [{}]",
            state.stt_threads,
            if state.stt_ready {
                "READY"
            } else {
                "MISSING — press F3 to download"
            }
        ));
        state.push_log(
            "Type a command + Enter, or press [F2] to speak. ([F9] Providers | [F6] Mode | [F4] Vision)",
        );
        state
    }

    /// Attaches resolved config save path and provider API-key environment overrides.
    #[must_use]
    pub fn with_runtime_env(
        mut self,
        config_path: Option<PathBuf>,
        env_keys: HashMap<String, String>,
    ) -> Self {
        let path_changed = self.config_path != config_path;
        self.config_path = config_path;
        let env_changed = !env_keys.is_empty();
        self.env_keys = env_keys;
        if path_changed || env_changed {
            self.rebuild_shared_provider(None);
        }
        self
    }

    /// Rebuilds the cached [`OpenAiProvider`] (e.g. after switching provider, updating an API key,
    /// or changing env keys) so `cached_api_keys` and Hands-Free warmup stay completely fresh.
    pub fn rebuild_shared_provider(&mut self, rt: Option<&Arc<tokio::runtime::Runtime>>) {
        let keys_path = resolve_keys_path(self.config_path.as_deref());
        self.credential_present = !resolve_keys_for_provider_at(
            keys_path.as_deref(),
            &self.env_keys,
            &self.active_config.intelligence.base_url,
            self.active_config.intelligence.preset.as_deref(),
            &self.active_config.intelligence.credential_target,
        )
        .is_empty();
        self.auth_optional = self.active_config.intelligence.auth_optional
            || is_loopback_provider_url(&self.active_config.intelligence.base_url);

        let mut run_cfg = self.active_config.intelligence.clone();
        run_cfg.vision_enabled = self.vision_enabled;
        let creds = Arc::new(EnvCredResolver::new_with_config_path(
            &run_cfg,
            self.env_keys.clone(),
            self.config_path.as_deref(),
        ));
        match OpenAiProvider::new(run_cfg, creds) {
            Ok(provider) => {
                provider.set_vision_enabled(self.vision_enabled);
                let arc = Arc::new(provider);
                self.shared_provider = Some(Arc::clone(&arc));
                *self
                    .warm_provider_slot
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::clone(&arc));
                if let Some(runtime) = rt {
                    runtime.spawn(async move {
                        arc.warm_connection().await;
                    });
                }
            }
            Err(err) => {
                self.shared_provider = None;
                *self
                    .warm_provider_slot
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                self.push_log(format!("Provider setup error: {err}"));
            }
        }
    }

    /// Warms HTTP connection pools, Windows shell caches, UIA worker, executor, SQLite, and
    /// optional Moonshine preload once in the background without blocking startup.
    pub fn spawn_warmup(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        ev_tx: Sender<SessionEvent>,
        hands_free: bool,
    ) {
        if let Some(provider) = self.shared_provider.clone() {
            rt.spawn(async move {
                provider.warm_connection().await;
            });
        }
        let warm_tx = ev_tx.clone();
        let warm_vision_flag = Arc::clone(&self.vision_flag);
        let warm_cdp_opt = (self.cdp_port > 0).then_some(self.cdp_port);
        let warm_fs_roots = self.active_config.paths.fs_roots.clone();
        let warm_db_path = default_database_path(&self.active_config);
        let _ = std::thread::Builder::new()
            .name("seadive-runtime-warmup".to_string())
            .spawn(move || {
                seadive_windows::warm_shell_caches();
                let mut warnings = Vec::new();
                let observer = match DesktopLoopObserver::connect_with_vision_flag(
                    warm_cdp_opt,
                    warm_vision_flag,
                ) {
                    Ok(o) => Some(Arc::new(o)),
                    Err(err) => {
                        warnings.push(format!("Observer warmup failed: {err}"));
                        None
                    }
                };
                let (executor, user_paths_hint) =
                    match DesktopExecutor::connect_with_user_scope(&warm_fs_roots) {
                        Ok(e) => {
                            let hint = e.filesystem_scope().map(|s| s.summary_hint().to_string());
                            (Some(Arc::new(e)), hint)
                        }
                        Err(err) => {
                            warnings.push(format!("Executor warmup failed: {err}"));
                            (None, None)
                        }
                    };
                let memory = match MemoryStore::open(&warm_db_path) {
                    Ok(m) => Some(Arc::new(m)),
                    Err(err) => {
                        warnings.push(format!("Memory store warmup failed: {err}"));
                        None
                    }
                };
                let _ = warm_tx.send(SessionEvent::RuntimeWarmed {
                    observer,
                    executor,
                    user_paths_hint,
                    memory,
                    warnings,
                });
            });
        if self.stt_ready && !hands_free && self.local_stt.is_none() {
            let model_dir = self.stt_model_dir.clone();
            let threads = self.stt_threads;
            let preload_tx = ev_tx.clone();
            let mut profile_snapshot = self.hw_profile.clone();
            rt.spawn(async move {
                match tokio::task::spawn_blocking(
                    move || -> anyhow::Result<Arc<LocalMoonshineStt>> {
                        seadive_windows::pin_current_thread_to_primary_p_core(true);
                        let stt = LocalMoonshineStt::load_cpu(&model_dir, threads)?;
                        // Run 100 ms synthetic micro-probe once per CPU brand (warms caches & OS pages).
                        if profile_snapshot.decoder_ms_per_token <= 0.0
                            && let Ok(ms_per_tok) = stt.run_decoder_micro_probe()
                        {
                            profile_snapshot.apply_measured_decoder_speed(ms_per_tok);
                            if let Some(p) = crate::hw_profile::default_hw_profile_path() {
                                let _ = crate::hw_profile::save_hw_profile(&p, &profile_snapshot);
                            }
                            tracing::info!(
                                decoder_ms_per_token = ms_per_tok,
                                est_finish_ms = profile_snapshot.estimated_finish_ms,
                                recommended_tier = ?profile_snapshot.recommended_tier,
                                "startup STT hardware profile calibrated"
                            );
                        }
                        Ok(stt)
                    },
                )
                .await
                {
                    Ok(Ok(stt)) => {
                        let _ = preload_tx.send(SessionEvent::VoiceSttLoaded(stt));
                    }
                    Ok(Err(err)) => {
                        tracing::warn!("Moonshine preload failed: {err}");
                    }
                    Err(err) => {
                        tracing::warn!("Moonshine preload task failed: {err}");
                    }
                }
            });
        }
        if hands_free {
            crate::voice::toggle_hands_free_mode(rt, self, ev_tx);
        }
    }

    /// Evicts cached Moonshine STT weights after 15 minutes idle on low-RAM (`<= 8-9 GiB`) hosts
    /// when Hands-Free and PTT are inactive; zero-copy mmap reloads cleanly under ~1 s on demand.
    pub fn maybe_evict_idle_stt(&mut self) -> bool {
        const IDLE_EVICT_AFTER: Duration = Duration::from_secs(15 * 60);
        if !self.hw_profile.is_low_ram()
            || self.hands_free_enabled
            || self.recording.is_some()
            || self.transcribing
            || self.last_voice_activity.elapsed() < IDLE_EVICT_AFTER
        {
            return false;
        }
        let dropped_local = self.local_stt.take().is_some();
        let dropped_cache = seadive_intelligence::evict_moonshine_engine_cache();
        if dropped_local || dropped_cache {
            self.push_log("Idle memory hygiene: evicted cached Moonshine weights (low-RAM mode).");
            true
        } else {
            false
        }
    }

    /// Toggles vision capture on BOTH the observer atomic flag and the active `OpenAiProvider`.
    pub fn toggle_vision(&mut self) -> bool {
        self.vision_enabled = !self.vision_enabled;
        self.vision_flag
            .store(self.vision_enabled, Ordering::Release);
        if let Some(provider) = &self.shared_provider {
            provider.set_vision_enabled(self.vision_enabled);
        }
        self.push_log(format!(
            "Vision capture toggled {}",
            if self.vision_enabled { "ON" } else { "OFF" }
        ));
        self.vision_enabled
    }

    fn persist_active_config(&self) {
        if let Some(path) = &self.config_path
            && let Err(err) = save_config(path, &self.active_config)
        {
            tracing::warn!(error = %err, "failed persisting config.toml preferences");
        }
    }

    /// Sets and persists the user's preferred approval mode in `config.toml`.
    pub fn set_approval_mode(&mut self, mode: ApprovalMode) {
        self.approval_mode = mode;
        self.active_config.preferences.approval_mode = Some(mode.as_str().to_string());
        self.persist_active_config();
    }

    /// Sets and persists the provider- and model-specific thinking mode in `config.toml`.
    pub fn set_thinking_mode(&mut self, rt: &Arc<tokio::runtime::Runtime>, mode: ThinkingMode) {
        self.active_config.intelligence.thinking_mode = mode;
        self.persist_active_config();
        self.rebuild_shared_provider(Some(rt));
        self.push_log(format!("Thinking mode set -> {}", mode.label()));
    }

    /// Sets and persists the automatic update check preference in `config.toml`.
    pub fn set_auto_check_updates(&mut self, enabled: bool) {
        self.active_config.preferences.auto_check_updates = enabled;
        self.persist_active_config();
    }

    /// Cycles the active approval policy when no task or voice capture is in progress.
    pub fn cycle_approval_mode(&mut self) -> ApprovalMode {
        if self.is_busy() || self.recording.is_some() || self.pending_approval.is_some() {
            self.push_log(
                "Finish or stop the current task/recording before switching approval mode.",
            );
            return self.approval_mode;
        }
        let next = self.approval_mode.cycle();
        self.set_approval_mode(next);
        self.push_log(format!(
            "Mode switched -> {} [Press F6 to cycle]",
            approval_mode_description(next)
        ));
        next
    }

    /// Dismisses any persistent screen annotation overlay.
    pub fn clear_overlay(&mut self) {
        self.sticky_overlay_active = false;
        if let Some(overlay) = &self.active_overlay {
            UiOverlaySink::clear(overlay.as_ref());
        }
    }

    /// Requests cancellation of the currently running task and clears any pending overlay.
    pub fn cancel_active_task(&mut self, reason: &str) {
        self.clear_overlay();
        hide_agent_cursor();
        if let Some(cancel) = &self.running_cancel {
            cancel.cancel();
            self.sync_pause_state(false, false);
            self.stage = "CANCELLING".to_string();
            if self.hands_free_enabled {
                self.set_notch(
                    "Stopping task...",
                    if self.hands_free_muted {
                        NotchStatus::Muted
                    } else {
                        NotchStatus::Paused
                    },
                    false,
                );
            }
            self.push_log(reason);
        }
    }

    /// Resolves a pending safety approval prompt cleanly.
    pub fn respond_approval(&mut self, approve: bool, deny_reason: &str) -> bool {
        if let Ok(mut slot) = self.pending_approval_slot.lock() {
            slot.take();
        }
        let Some(pending) = self.pending_approval.take() else {
            return false;
        };
        self.clear_overlay();
        if approve {
            self.stage = "EXECUTING".to_string();
            let _ = pending.responder.send(ApprovalDecision::Approve);
        } else {
            self.stage = "DENIED".to_string();
            let _ = pending.responder.send(ApprovalDecision::Deny {
                reason: deny_reason.to_string(),
            });
        }
        true
    }

    pub fn push_log(&mut self, msg: impl Into<String>) {
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.pop_front();
        }
        let raw = msg.into();
        let trimmed = raw.trim();
        let clean = if !trimmed
            .bytes()
            .any(|b| b == b'\n' || b == b'\r' || b == b'\t')
            && !trimmed.contains("  ")
        {
            if trimmed.len() == raw.len() {
                raw
            } else {
                trimmed.to_string()
            }
        } else {
            trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        self.logs.push_back(clean);
    }

    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.running_cancel.is_some()
            || self.transcribing
            || self.downloading_stt
            || self.stt_loading
    }

    fn sync_pause_state(&mut self, auto_paused: bool, user_paused: bool) {
        self.voice_auto_paused = auto_paused;
        self.hands_free_paused = user_paused;
        if let Some(rt) = &self.hands_free_runtime {
            rt.set_paused(user_paused);
        }
    }

    /// Returns `true` when `ev` belongs to an older or inactive Hands-Free generation.
    #[must_use]
    pub fn is_stale_hands_free_event(&self, ev: &SessionEvent) -> bool {
        let event_gen = match ev {
            SessionEvent::VoiceTranscript { hands_free_gen, .. }
            | SessionEvent::VoiceSilence { hands_free_gen, .. }
            | SessionEvent::VoiceError { hands_free_gen, .. } => *hands_free_gen,
            SessionEvent::HandsFreeSpeechStarted { generation }
            | SessionEvent::HandsFreeStarted { generation, .. } => Some(*generation),
            _ => None,
        };
        event_gen.is_some_and(|g| !self.hands_free_enabled || g != self.hands_free_gen)
    }

    /// Explicitly sets task pause state while synchronizing `HandsFreeRuntime` and the notch.
    pub fn set_task_paused(&mut self, paused: bool, log_msg: &str) -> bool {
        let Some(ctrl) = self.running_control.clone() else {
            return false;
        };
        if paused {
            ctrl.pause();
            self.sync_pause_state(false, true);
            self.stage = "PAUSED".to_string();
            if self.hands_free_enabled {
                self.set_notch(
                    "Paused — tap Resume or type to steer.",
                    NotchStatus::Paused,
                    false,
                );
            }
        } else {
            ctrl.resume();
            self.sync_pause_state(false, false);
            self.stage = "EXECUTING".to_string();
            if self.hands_free_enabled {
                let st = if self.hands_free_muted {
                    NotchStatus::Muted
                } else {
                    NotchStatus::Acting
                };
                self.set_notch(
                    self.last_turn_display_text
                        .clone()
                        .unwrap_or_else(|| "Resuming...".to_string()),
                    st,
                    false,
                );
            }
        }
        self.push_log(log_msg);
        true
    }

    /// Resumes a paused active task and keeps `HandsFreeRuntime` and the floating notch in sync.
    pub fn resume_paused_task(&mut self, log_msg: &str) -> bool {
        if self
            .running_control
            .as_ref()
            .is_some_and(TaskControl::is_paused)
        {
            self.set_task_paused(false, log_msg)
        } else {
            false
        }
    }

    /// Toggles pause/resume based on `running_control.is_paused()`, keeping Hands-Free in sync.
    pub fn toggle_task_pause(&mut self, pause_log: &str, resume_log: &str) -> Option<bool> {
        let is_paused = self.running_control.as_ref()?.is_paused();
        if is_paused {
            self.set_task_paused(false, resume_log);
            Some(false)
        } else {
            self.set_task_paused(true, pause_log);
            Some(true)
        }
    }

    fn prepare_active_run(&mut self, stage: &str, notch_msg: String) {
        self.last_turn_display_text = None;
        self.pending_steer_ack = false;
        self.sync_pause_state(false, false);
        self.stage = stage.to_string();
        if self.hands_free_enabled {
            let st = if self.hands_free_muted {
                NotchStatus::Muted
            } else {
                NotchStatus::Thinking
            };
            self.set_notch(notch_msg, st, false);
        }
    }

    fn idle_hands_free_stage_and_notch(&self) -> (&'static str, &'static str, NotchStatus) {
        if self.hands_free_muted {
            ("HANDS-FREE (MUTED)", "Mic muted.", NotchStatus::Muted)
        } else if self.hands_free_paused {
            ("HANDS-FREE (PAUSED)", "Paused.", NotchStatus::Paused)
        } else {
            (
                "HANDS-FREE (EN)",
                "Listening... say a command",
                NotchStatus::Listening,
            )
        }
    }

    /// Updates the cached Hands-Free floating notch state and pushes to the Win32 overlay if open.
    pub fn set_notch(&mut self, text: impl Into<String>, status: NotchStatus, animate: bool) {
        self.notch_text = text.into();
        self.notch_status = status;
        self.push_notch_snapshot(animate);
    }

    pub fn push_notch_snapshot(&self, animate_typing: bool) {
        if let Some(notch) = &self.hands_free_notch {
            let _ = notch.update(NotchSnapshot {
                text: self.notch_text.clone(),
                status: self.notch_status,
                muted: self.hands_free_muted,
                paused: self.hands_free_paused,
                has_active_task: self.running_cancel.is_some(),
                animate_typing,
            });
        }
    }

    /// Closes Hands-Free listening, cancels pending startup downloads, and dismisses the notch.
    pub fn stop_hands_free(&mut self) {
        let was_voice_auto_paused = self.voice_auto_paused && !self.hands_free_paused;
        let has_steering_draft = !self.input.trim().is_empty();
        self.hands_free_gen = self.hands_free_gen.wrapping_add(1);
        if let Some(cancel) = self.hands_free_cancel.take() {
            cancel.cancel();
        }
        self.hands_free_enabled = false;
        self.hands_free_muted = false;
        self.hands_free_paused = false;
        self.voice_auto_paused = false;
        self.hands_free_audio_level
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        if let Some(runtime) = self.hands_free_runtime.take() {
            drop_hands_free_async(runtime);
        }
        if let Some(notch) = self.hands_free_notch.take() {
            let _ = notch.hide();
            drop(notch);
        }
        // Turning Hands-Free off must never strand a task that voice onset auto-paused.
        if was_voice_auto_paused
            && let Some(ctrl) = &self.running_control
            && ctrl.is_paused()
        {
            if has_steering_draft {
                self.stage = "PAUSED (STEERING)".to_string();
            } else {
                ctrl.resume();
                if self.running_cancel.is_some() {
                    self.stage = "EXECUTING".to_string();
                }
            }
        }
        if self.running_cancel.is_none() {
            self.stage = "IDLE".to_string();
        }
    }

    /// Gracefully shuts down active tasks, downloads, overlays, and Hands-Free workers.
    pub fn shutdown(&mut self) {
        if let Some(cancel) = self.provider_fetch_cancel.take() {
            cancel.cancel();
        }
        if let Some(cancel) = self.stt_cancel.take() {
            cancel.cancel();
        }
        let _ = self.respond_approval(false, "application closed");
        if let Some(cancel) = self.running_cancel.take() {
            cancel.cancel();
        }
        self.running_control = None;
        self.recording.take();
        if let Some(stream) = self.recording_stream.take() {
            stream.abort.store(true, Ordering::Release);
        }
        self.clear_overlay();
        self.stop_hands_free();
        shutdown_agent_cursor();
    }

    /// Routes mid-flight text/voice into an active [`TaskControl`]; returns `false` if no task is active.
    pub fn apply_mid_flight_steering(&mut self, raw: &str) -> bool {
        let Some(ctrl) = self.running_control.clone() else {
            return false;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return true;
        }
        match parse_steering_command(trimmed) {
            SteeringCommand::Abort => {
                ctrl.cancel();
                self.last_turn_display_text = None;
                self.pending_steer_ack = false;
                self.sync_pause_state(false, false);
                self.stage = "CANCELLING".to_string();
                let st = if self.hands_free_muted {
                    NotchStatus::Muted
                } else {
                    NotchStatus::Paused
                };
                self.set_notch("Stopping...", st, false);
                self.push_log("Steered (local): cancelling active task.");
            }
            SteeringCommand::Pause => {
                ctrl.pause();
                self.sync_pause_state(false, true);
                self.stage = "PAUSED".to_string();
                self.set_notch(
                    "Paused — tap Resume or type to steer.",
                    NotchStatus::Paused,
                    false,
                );
                self.push_log(
                    "Task paused — speak [F2] or type prompt + Enter to steer, or empty Enter to resume.",
                );
            }
            SteeringCommand::Resume => {
                ctrl.resume();
                self.last_turn_display_text = None;
                self.pending_steer_ack = false;
                self.sync_pause_state(false, false);
                self.stage = "EXECUTING".to_string();
                let st = if self.hands_free_muted {
                    NotchStatus::Muted
                } else {
                    NotchStatus::Acting
                };
                self.set_notch("Resuming...", st, false);
                self.push_log("Steered (local): resumed active task.");
            }
            SteeringCommand::NudgeCursor { .. }
            | SteeringCommand::ClickHere
            | SteeringCommand::ContextSteer(_) => {
                ctrl.steer(trimmed);
                self.pending_steer_ack = true;
                self.sync_pause_state(false, false);
                self.stage = "STEERING".to_string();
                let st = if self.hands_free_muted {
                    NotchStatus::Muted
                } else {
                    NotchStatus::Thinking
                };
                let msg = format!("Got it — {}", ellipsize(trimmed, 80));
                self.last_turn_display_text = Some(msg.clone());
                self.set_notch(msg, st, true);
                self.push_log(format!(
                    "Mid-flight steer queued (context-aware): \"{}\"",
                    ellipsize(trimmed, 90)
                ));
            }
        }
        true
    }

    /// Cancels any previous in-flight `/models` request and fetches models for `target`.
    pub fn start_models_fetch(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        ev_tx: &Sender<SessionEvent>,
        target: &ProviderTarget,
    ) -> u64 {
        if let Some(prev_cancel) = self.provider_fetch_cancel.take() {
            prev_cancel.cancel();
        }
        self.provider_fetch_seq = self.provider_fetch_seq.saturating_add(1);
        let request_id = self.provider_fetch_seq;
        let cancel = CancelToken::new();
        self.provider_fetch_cancel = Some(cancel.clone());
        let models_target = crate::providers::ModelsTarget {
            label: target.name.clone(),
            base_url: target.base_url.clone(),
            preset_id: Some(target.id.clone()),
            credential_target: Some(target.credential_target.clone()),
            auth_optional: target.auth_optional,
            env_vars: Vec::new(),
        };
        let env_keys = self.env_keys.clone();
        let cfg_path = self.config_path.clone();
        let timeout = Duration::from_millis(self.active_config.intelligence.timeout_ms.max(8_000));
        let tx = ev_tx.clone();
        rt.spawn(async move {
            let res = fetch_models_for_target_at(
                &models_target,
                &env_keys,
                cfg_path.as_deref(),
                timeout,
                &cancel,
            )
            .await
            .map(|(list, _)| list)
            .map_err(|e| format_user_error(&e.to_string()));
            if !cancel.is_cancelled() {
                let _ = tx.send(SessionEvent::ProviderModelsLoaded {
                    request_id,
                    models: res,
                });
            }
        });
        request_id
    }

    fn rebuild_if_active_target(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        credential_target: &str,
    ) {
        if self
            .active_config
            .intelligence
            .credential_target
            .eq_ignore_ascii_case(credential_target)
        {
            self.rebuild_shared_provider(Some(rt));
        }
    }

    /// Saves a provider API key into the shared DPAPI `keys.dpapi` store and rebuilds the active
    /// provider if `credential_target` matches the active configuration.
    pub fn update_api_key(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        credential_target: &str,
        secret: &str,
    ) -> anyhow::Result<()> {
        store_credential_at(self.config_path.as_deref(), credential_target, secret)?;
        self.rebuild_if_active_target(rt, credential_target);
        Ok(())
    }

    /// Adds a named API key into the shared DPAPI `keys.dpapi` store and refreshes active state.
    pub fn add_api_key(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        credential_target: &str,
        name: Option<&str>,
        secret: &str,
    ) -> anyhow::Result<ProviderKeyMeta> {
        let path = resolve_keys_path(self.config_path.as_deref())
            .ok_or_else(|| anyhow::anyhow!("cannot determine encrypted key store path"))?;
        let meta = add_provider_key(&path, credential_target, name, secret)?;
        self.rebuild_if_active_target(rt, credential_target);
        Ok(meta)
    }

    /// Renames a saved API key in the shared DPAPI `keys.dpapi` store.
    pub fn rename_api_key(
        &mut self,
        credential_target: &str,
        key_id: u64,
        new_name: &str,
    ) -> anyhow::Result<()> {
        let path = resolve_keys_path(self.config_path.as_deref())
            .ok_or_else(|| anyhow::anyhow!("cannot determine encrypted key store path"))?;
        rename_provider_key(&path, credential_target, key_id, new_name)?;
        Ok(())
    }

    /// Enables or disables a saved API key. Returns `Err(KeyStoreError::LastEnabledKey)` when
    /// trying to turn off the last toggled-on key for a provider.
    pub fn set_api_key_enabled(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        credential_target: &str,
        key_id: u64,
        enabled: bool,
    ) -> Result<(), KeyStoreError> {
        let path =
            resolve_keys_path(self.config_path.as_deref()).ok_or(KeyStoreError::MissingPath)?;
        set_provider_key_enabled(&path, credential_target, key_id, enabled)?;
        self.rebuild_if_active_target(rt, credential_target);
        Ok(())
    }

    /// Reorders a saved API key up (`delta < 0`) or down (`delta > 0`) in failover priority order.
    pub fn move_api_key(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        credential_target: &str,
        key_id: u64,
        delta: isize,
    ) -> anyhow::Result<()> {
        let path = resolve_keys_path(self.config_path.as_deref())
            .ok_or_else(|| anyhow::anyhow!("cannot determine encrypted key store path"))?;
        move_provider_key(&path, credential_target, key_id, delta)?;
        self.rebuild_if_active_target(rt, credential_target);
        Ok(())
    }

    /// Deletes a single saved API key from the shared DPAPI `keys.dpapi` store.
    pub fn delete_api_key(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        credential_target: &str,
        key_id: u64,
    ) -> anyhow::Result<()> {
        let path = resolve_keys_path(self.config_path.as_deref())
            .ok_or_else(|| anyhow::anyhow!("cannot determine encrypted key store path"))?;
        delete_provider_key(&path, credential_target, key_id)?;
        self.rebuild_if_active_target(rt, credential_target);
        Ok(())
    }

    /// Switches active provider + model, persists `config.toml`, and refreshes the live client.
    pub fn activate_provider_and_model(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        target: &ProviderTarget,
        model: &str,
    ) -> anyhow::Result<()> {
        let save_path = self.config_path.clone();
        let display_name = switch_provider_in_config(
            &mut self.active_config,
            &target.id,
            Some(model),
            save_path.as_deref(),
        )?;
        self.provider_label = display_name.clone();
        self.model = self.active_config.intelligence.model.clone();
        self.base_url = self.active_config.intelligence.base_url.clone();
        self.rebuild_shared_provider(Some(rt));
        self.push_log(format!(
            "Switched provider -> {display_name} ({}) [Key: {}]",
            self.model,
            if self.credential_present {
                "OK"
            } else if self.auth_optional {
                "LOCAL/OPT"
            } else {
                "MISSING"
            }
        ));
        Ok(())
    }

    /// Adds a custom OpenAI-compatible provider atomically via shared validation and persistence.
    pub fn add_custom_provider(
        &mut self,
        name: &str,
        base_url: &str,
        model: Option<&str>,
        api_key: Option<&str>,
        no_auth: bool,
    ) -> anyhow::Result<CustomProviderProfile> {
        let save_path = self.config_path.clone();
        add_custom_provider_in_config_at(
            &mut self.active_config,
            name,
            base_url,
            model,
            api_key,
            no_auth,
            false,
            save_path.as_deref(),
        )
    }

    /// Removes a custom provider, resets active state if needed, and rebuilds the live client.
    pub fn remove_custom_provider(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        name: &str,
    ) -> anyhow::Result<CustomProviderProfile> {
        let save_path = self.config_path.clone();
        let (removed, was_active) = remove_custom_provider_in_config_at(
            &mut self.active_config,
            name,
            save_path.as_deref(),
        )?;
        if was_active {
            self.provider_label = active_provider_display_name(&self.active_config.intelligence);
            self.model = self.active_config.intelligence.model.clone();
            self.base_url = self.active_config.intelligence.base_url.clone();
            self.rebuild_shared_provider(Some(rt));
            self.push_log(format!(
                "Removed active custom provider `{}`; reverted to {} ({}).",
                removed.name, self.provider_label, self.model
            ));
        }
        Ok(removed)
    }

    /// Updates memory and active window telemetry strings.
    pub fn refresh_system_metrics(&mut self) {
        if let Ok(res) = current_process_resources() {
            let ws_mb = res.working_set_bytes as f64 / (1024.0 * 1024.0);
            let priv_mb = res.private_bytes as f64 / (1024.0 * 1024.0);
            self.memory_label = format!("WS {ws_mb:.1} MiB | Priv {priv_mb:.1} MiB");
        }
        if self.running_cancel.is_none()
            && let Ok(win) = active_window()
        {
            let proc_name = win.process_name.as_deref().unwrap_or("?");
            self.active_window_label = format!("{} [{}] {}", win.id, proc_name, win.title);
        }
    }

    /// Applies an incoming [`SessionEvent`]. Returns `Some(command)` when a voice or notch event
    /// should launch a brand new idle task.
    pub fn apply_event(&mut self, ev: SessionEvent) -> Option<String> {
        match ev {
            SessionEvent::VoiceTranscript {
                text,
                audio_duration_ms,
                inference_ms,
                load_ms,
                hands_free_gen,
            } => {
                if let Some(event_gen) = hands_free_gen {
                    if !self.hands_free_enabled || event_gen != self.hands_free_gen {
                        self.push_log("Ignored stale Hands-Free transcript.");
                        return None;
                    }
                } else {
                    self.transcribing = false;
                }
                let timing = match load_ms {
                    Some(l) => format!(
                        "loaded {l}ms + {inference_ms}ms CPU for {audio_duration_ms}ms audio"
                    ),
                    None => format!("{inference_ms}ms CPU for {audio_duration_ms}ms audio"),
                };
                self.push_log(format!("Voice (Moonshine {timing}): \"{text}\""));
                // Never execute or steer from a buffered Hands-Free transcript after mute/pause/off.
                if hands_free_gen.is_some() && (self.hands_free_muted || self.hands_free_paused) {
                    self.push_log("Ignored buffered voice transcript while muted/paused/off.");
                    return None;
                }
                if self.apply_mid_flight_steering(&text) {
                    return None;
                }
                if self.is_busy() {
                    return None;
                }
                if self.hands_free_enabled {
                    self.set_notch(
                        format!("\"{}\"", ellipsize(&text, 90)),
                        NotchStatus::Thinking,
                        true,
                    );
                }
                return Some(text);
            }
            SessionEvent::VoiceSilence {
                audio_duration_ms,
                inference_ms,
                load_ms,
                hands_free_gen,
            } => {
                if let Some(event_gen) = hands_free_gen {
                    if !self.hands_free_enabled || event_gen != self.hands_free_gen {
                        return None;
                    }
                } else {
                    self.transcribing = false;
                }
                let timing = match load_ms {
                    Some(l) => format!(" (loaded {l}ms + {inference_ms}ms CPU)"),
                    None => format!(" ({inference_ms}ms CPU)"),
                };
                self.push_log(format!(
                    "No speech detected in {audio_duration_ms}ms clip{timing}."
                ));
                if let Some(ctrl) = &self.running_control {
                    if self.voice_auto_paused && !self.hands_free_paused && ctrl.is_paused() {
                        if self.input.is_empty() {
                            ctrl.resume();
                            self.voice_auto_paused = false;
                            self.stage = "EXECUTING".to_string();
                            if self.hands_free_enabled {
                                let st = if self.hands_free_muted {
                                    NotchStatus::Muted
                                } else {
                                    NotchStatus::Acting
                                };
                                self.set_notch(
                                    self.last_turn_display_text
                                        .clone()
                                        .unwrap_or_else(|| "Working on that...".to_string()),
                                    st,
                                    false,
                                );
                            }
                        } else {
                            self.voice_auto_paused = false;
                            self.stage = "PAUSED (STEERING)".to_string();
                        }
                    }
                } else {
                    self.voice_auto_paused = false;
                    self.stage = if self.hands_free_enabled {
                        self.idle_hands_free_stage_and_notch().0.to_string()
                    } else {
                        "IDLE".to_string()
                    };
                    if self.hands_free_enabled && !self.hands_free_muted && !self.hands_free_paused
                    {
                        self.set_notch(
                            self.last_turn_display_text
                                .clone()
                                .unwrap_or_else(|| "Listening... say a command".to_string()),
                            NotchStatus::Listening,
                            false,
                        );
                    }
                }
            }
            SessionEvent::VoiceSttLoaded(stt) => {
                self.local_stt = Some(stt);
                self.last_voice_activity = Instant::now();
                self.stt_ready = true;
                self.stt_loading = false;
                self.refresh_system_metrics();
            }
            SessionEvent::VoiceModelReady(path) => {
                self.downloading_stt = false;
                self.stt_loading = false;
                self.stt_cancel = None;
                self.transcribing = false;
                self.stt_ready = true;
                self.stt_model_dir = path.clone();
                if self.running_cancel.is_none() {
                    self.stage = if self.hands_free_enabled {
                        self.idle_hands_free_stage_and_notch().0.to_string()
                    } else {
                        "IDLE".to_string()
                    };
                }
                self.push_log(format!(
                    "Moonshine Medium CPU model ready at {}. Press [F2] to speak or [F7] for Hands-Free.",
                    path.display()
                ));
            }
            SessionEvent::VoiceError {
                error,
                hands_free_gen,
            } => {
                if let Some(event_gen) = hands_free_gen {
                    if !self.hands_free_enabled || event_gen != self.hands_free_gen {
                        return None;
                    }
                } else {
                    self.transcribing = false;
                    self.downloading_stt = false;
                    self.stt_loading = false;
                    self.stt_cancel = None;
                }
                if let Some(ctrl) = &self.running_control {
                    if self.voice_auto_paused && !self.hands_free_paused && ctrl.is_paused() {
                        if self.input.is_empty() {
                            ctrl.resume();
                            self.voice_auto_paused = false;
                            self.stage = "EXECUTING".to_string();
                        } else {
                            self.voice_auto_paused = false;
                            self.stage = "PAUSED (STEERING)".to_string();
                        }
                    }
                } else {
                    self.voice_auto_paused = false;
                    self.stage = if self.hands_free_enabled {
                        self.idle_hands_free_stage_and_notch().0.to_string()
                    } else {
                        "IDLE".to_string()
                    };
                }
                if hands_free_gen.is_some()
                    && self.hands_free_enabled
                    && self.hands_free_runtime.is_none()
                {
                    self.stop_hands_free();
                } else if self.hands_free_enabled {
                    self.set_notch(ellipsize(&error, 120), NotchStatus::Error, false);
                }
                self.push_log(format!("Voice error: {error}"));
            }
            SessionEvent::HandsFreeSpeechStarted { generation } => {
                if !self.hands_free_enabled
                    || generation != self.hands_free_gen
                    || self.hands_free_muted
                    || self.hands_free_paused
                {
                    return None;
                }
                if let Some(ctrl) = &self.running_control {
                    if !ctrl.is_paused() {
                        ctrl.pause();
                        self.voice_auto_paused = true;
                        self.stage = "PAUSED (VOICE)".to_string();
                        self.set_notch("Listening to you...", NotchStatus::Hearing, false);
                        self.push_log("Hands-Free speech detected — paused active execution.");
                    }
                } else {
                    self.stage = "LISTENING (HF)".to_string();
                    self.set_notch("Listening...", NotchStatus::Hearing, false);
                }
            }
            SessionEvent::HandsFreeStarted {
                generation,
                runtime,
            } => {
                if self.hands_free_enabled && generation == self.hands_free_gen {
                    self.hands_free_cancel = None;
                    runtime.set_muted(self.hands_free_muted);
                    runtime.set_paused(self.hands_free_paused);
                    self.hands_free_runtime = Some(*runtime);
                    let (idle_stage, idle_msg, idle_status) =
                        self.idle_hands_free_stage_and_notch();
                    let task_paused = self
                        .running_control
                        .as_ref()
                        .is_some_and(TaskControl::is_paused);
                    if self.running_cancel.is_some() {
                        if task_paused {
                            self.stage = if self.voice_auto_paused {
                                "PAUSED (VOICE)".to_string()
                            } else {
                                "PAUSED".to_string()
                            };
                        } else if matches!(
                            self.stage.as_str(),
                            "LOADING HANDS-FREE" | "HANDS-FREE (EN)" | "LISTENING (HF)"
                        ) {
                            self.stage = "EXECUTING".to_string();
                        }
                    } else {
                        self.stage = idle_stage.to_string();
                    }
                    if self.running_cancel.is_none() {
                        self.set_notch(idle_msg, idle_status, false);
                    } else if task_paused && !self.voice_auto_paused {
                        self.set_notch(
                            "Paused — tap Resume or type to steer.",
                            NotchStatus::Paused,
                            false,
                        );
                    } else {
                        self.push_notch_snapshot(false);
                    }
                    self.refresh_system_metrics();
                    self.push_log(
                        "[F7] Hands-Free English ON — shortcuts: Ctrl+Alt+M Mute | Ctrl+Alt+P Pause | Ctrl+Alt+S Stop | Ctrl+Alt+T Type.",
                    );
                } else {
                    drop_hands_free_async(*runtime);
                }
            }
            SessionEvent::Overlay(action) => match action {
                OverlayAction::Dismiss => {
                    self.sticky_overlay_active = false;
                    self.push_log("Screen overlay turned off.");
                }
                OverlayAction::Approve => {
                    let _ = self.respond_approval(true, "");
                    self.push_log("Action approved via overlay.");
                }
                OverlayAction::Deny => {
                    let _ = self.respond_approval(false, "denied by user via overlay");
                    self.push_log("Action denied via overlay.");
                }
            },
            SessionEvent::Notch(action) => {
                if !self.hands_free_enabled {
                    return None;
                }
                match action {
                    NotchAction::ToggleMute => {
                        self.hands_free_muted = !self.hands_free_muted;
                        if let Some(rt) = &self.hands_free_runtime {
                            rt.set_muted(self.hands_free_muted);
                        }
                        if self.hands_free_muted {
                            if self.voice_auto_paused
                                && !self.hands_free_paused
                                && let Some(ctrl) = &self.running_control
                            {
                                if self.input.is_empty() {
                                    ctrl.resume();
                                    self.voice_auto_paused = false;
                                    self.stage = "EXECUTING".to_string();
                                } else {
                                    self.voice_auto_paused = false;
                                    self.stage = "PAUSED (STEERING)".to_string();
                                }
                            }
                            if self.running_cancel.is_none() {
                                self.stage = "HANDS-FREE (MUTED)".to_string();
                            }
                            let msg = if self.notch_text.trim().is_empty()
                                || self.notch_text == "Listening... say a command"
                            {
                                "Mic muted.".to_string()
                            } else {
                                self.notch_text.clone()
                            };
                            self.set_notch(msg, NotchStatus::Muted, false);
                            self.push_log("Hands-Free mic muted.");
                        } else {
                            if self.running_cancel.is_none() {
                                self.stage = self.idle_hands_free_stage_and_notch().0.to_string();
                            }
                            let awaiting = matches!(
                                self.stage.as_str(),
                                "AWAITING APPROVAL" | "AWAITING ANSWER"
                            );
                            let task_paused = self
                                .running_control
                                .as_ref()
                                .is_some_and(TaskControl::is_paused);
                            let (msg, st) =
                                if self.hands_free_paused && self.running_cancel.is_none() {
                                    ("Paused.".to_string(), NotchStatus::Paused)
                                } else if self.hands_free_paused || task_paused {
                                    (
                                        "Paused — tap Resume or type to steer.".to_string(),
                                        NotchStatus::Paused,
                                    )
                                } else if awaiting {
                                    (self.notch_text.clone(), NotchStatus::Paused)
                                } else if self.running_cancel.is_some() {
                                    (
                                        self.last_turn_display_text
                                            .clone()
                                            .unwrap_or_else(|| "Working on that...".to_string()),
                                        NotchStatus::Acting,
                                    )
                                } else {
                                    (
                                        "Listening... say a command".to_string(),
                                        NotchStatus::Listening,
                                    )
                                };
                            self.set_notch(msg, st, false);
                            self.push_log("Hands-Free mic unmuted.");
                        }
                    }
                    NotchAction::TogglePause => {
                        let next_paused = !self.hands_free_paused;
                        if self.running_control.is_some() {
                            let log_msg = if next_paused {
                                "Paused via floating notch."
                            } else {
                                "Resumed via floating notch."
                            };
                            self.set_task_paused(next_paused, log_msg);
                        } else {
                            self.sync_pause_state(false, next_paused);
                            let (st_label, msg, st) = self.idle_hands_free_stage_and_notch();
                            self.stage = st_label.to_string();
                            self.set_notch(msg, st, false);
                            self.push_log(if self.hands_free_paused {
                                "Hands-Free listening paused."
                            } else {
                                "Hands-Free listening resumed."
                            });
                        }
                    }
                    NotchAction::Stop => {
                        if self.running_cancel.is_some() {
                            self.cancel_active_task("Stopped active task via floating notch.");
                        } else {
                            self.stop_hands_free();
                            self.refresh_system_metrics();
                            self.push_log("Hands-Free English OFF — stopped via floating notch.");
                        }
                    }
                    NotchAction::SubmitText(text) => {
                        let trimmed = text.trim();
                        if trimmed.is_empty() {
                            return None;
                        }
                        if self.apply_mid_flight_steering(trimmed) {
                            return None;
                        }
                        if self.is_busy() {
                            return None;
                        }
                        self.push_log(format!("Notch command: \"{trimmed}\""));
                        let st = if self.hands_free_muted {
                            NotchStatus::Muted
                        } else {
                            NotchStatus::Thinking
                        };
                        self.set_notch(format!("\"{}\"", ellipsize(trimmed, 90)), st, true);
                        return Some(trimmed.to_string());
                    }
                }
            }
            SessionEvent::Agent(ae) => match ae {
                AgentEvent::Observing { turn } => {
                    if self.pending_steer_ack {
                        return None;
                    }
                    self.stage = "OBSERVING".to_string();
                    self.turn_label = format_turn_label(turn, self.max_turns);
                    if self.hands_free_enabled
                        && self.last_turn_display_text.is_none()
                        && !self.hands_free_muted
                    {
                        self.set_notch("Looking at your screen...", NotchStatus::Thinking, false);
                    }
                }
                AgentEvent::Observed {
                    turn: _,
                    window_title,
                    browser_url,
                    has_screenshot: _,
                } => {
                    if let Some(title) = window_title {
                        self.active_window_label = title;
                    }
                    self.browser_url = browser_url.unwrap_or_else(|| "<none>".to_string());
                }
                AgentEvent::Planning { turn } => {
                    if self.pending_steer_ack {
                        return None;
                    }
                    self.stage = "PLANNING".to_string();
                    self.turn_label = format_turn_label(turn, self.max_turns);
                    if self.hands_free_enabled && !self.hands_free_paused {
                        let text = self
                            .last_turn_display_text
                            .clone()
                            .unwrap_or_else(|| "Thinking...".to_string());
                        let st = if self.hands_free_muted {
                            NotchStatus::Muted
                        } else {
                            NotchStatus::Thinking
                        };
                        self.set_notch(text, st, false);
                    }
                }
                AgentEvent::Planned {
                    turn,
                    done,
                    summary,
                    display_text,
                    step_count,
                    model_latency_ms,
                } => {
                    if self.pending_steer_ack {
                        return None;
                    }
                    self.model_latency_ms = Some(model_latency_ms);
                    self.stage = if step_count > 0 {
                        "EXECUTING".to_string()
                    } else {
                        "FINISHING".to_string()
                    };
                    let conversational = display_text
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .or_else(|| {
                            let s = summary.trim();
                            (!s.is_empty()).then(|| ellipsize(s, 140))
                        });
                    if let Some(msg) = conversational {
                        self.last_turn_display_text = Some(msg.clone());
                        if self.hands_free_enabled {
                            let st = if self.hands_free_muted {
                                NotchStatus::Muted
                            } else if self.hands_free_paused {
                                NotchStatus::Paused
                            } else if step_count > 0 {
                                NotchStatus::Acting
                            } else if done {
                                NotchStatus::Completed
                            } else {
                                NotchStatus::Thinking
                            };
                            self.set_notch(msg, st, true);
                        }
                    }
                    if step_count > 0 && !summary.trim().is_empty() {
                        self.push_log(format!("[Turn {turn}] {}", ellipsize(summary.trim(), 110)));
                    } else if step_count == 0 && !done && !summary.trim().is_empty() {
                        self.push_log(format!(
                            "[Turn {turn}] (observing) {}",
                            ellipsize(summary.trim(), 100)
                        ));
                    }
                }
                AgentEvent::TurnExecuted {
                    turn,
                    final_state: _,
                    audit,
                    error,
                } => {
                    for entry in &audit {
                        let is_noise_wait = entry.target.starts_with("wait(")
                            || entry.target.starts_with("observe(");
                        if !entry.verified || entry.authorization_result == "denied" {
                            let detail = if entry.authorization_result == "denied" {
                                "denied".to_string()
                            } else {
                                ellipsize(&format_user_error(&entry.outcome), 100)
                            };
                            self.push_log(format!("  x {} ({detail})", entry.target));
                        } else if !is_noise_wait {
                            self.push_log(format!("  ok: {}", ellipsize(&entry.target, 110)));
                        }
                    }
                    if let Some(err) = error {
                        let summarized = ellipsize(&format_user_error(&err), 140);
                        let already_shown = audit
                            .last()
                            .is_some_and(|e| !e.verified || e.authorization_result == "denied");
                        if !already_shown {
                            self.push_log(format!("[Turn {turn}] Error: {summarized}"));
                        }
                    }
                }
                AgentEvent::Steered { note } => {
                    self.pending_steer_ack = false;
                    self.stage = "STEERED".to_string();
                    self.push_log(format!("  [Steered] {}", ellipsize(&note, 110)));
                }
                AgentEvent::Retrying { turn, reason } => {
                    self.stage = "RETRYING".to_string();
                    self.push_log(format!(
                        "[Turn {turn}] Model plan rejected — retrying: {}",
                        ellipsize(&reason, 110)
                    ));
                }
                AgentEvent::Question { text } => {
                    self.stage = "AWAITING ANSWER".to_string();
                    if self.hands_free_enabled {
                        self.set_notch(ellipsize(&text, 160), NotchStatus::Paused, true);
                    }
                    self.push_log(format!("  [Question] {}", ellipsize(&text, 120)));
                }
                AgentEvent::OverlayUpdated { active } => {
                    self.sticky_overlay_active = active;
                    if active {
                        self.push_log("  Screen overlay active ([F8] or [Esc] to clear).");
                    }
                }
                AgentEvent::TurnTelemetry {
                    turn,
                    observe_ms,
                    som_ms,
                    encode_ms,
                    usage,
                } => {
                    tracing::info!(
                        turn,
                        observe_ms,
                        som_ms,
                        encode_ms,
                        ttft_ms = usage.ttft_ms,
                        llm_ms = usage.total_ms,
                        prompt_tokens = usage.prompt_tokens,
                        cached_tokens = usage.cached_tokens,
                        completion_tokens = usage.completion_tokens,
                        reasoning_tokens = usage.reasoning_tokens,
                        wire_bytes = usage.wire_bytes,
                        image_bytes = usage.image_bytes,
                        "turn telemetry"
                    );
                }
                AgentEvent::FastPathTriggered { .. }
                | AgentEvent::ObserveBreakdown { .. }
                | AgentEvent::StepTelemetry { .. } => {}
            },
            SessionEvent::ApprovalNeeded {
                step,
                fingerprint,
                responder,
            } => {
                self.stage = "AWAITING APPROVAL".to_string();
                if self.hands_free_enabled {
                    self.set_notch(
                        format!("Confirm: {}", ellipsize(&step.action.target_summary(), 90)),
                        NotchStatus::Paused,
                        true,
                    );
                }
                if let Ok(mut slot) = self.pending_approval_slot.lock() {
                    *slot = Some(responder.clone());
                }
                if let Some(overlay) = &self.active_overlay {
                    UiOverlaySink::show(
                        overlay.as_ref(),
                        OverlayCue {
                            title: "Confirm Action (Y/N)".to_string(),
                            message: format!(
                                "[{}] {}",
                                step.action.permission_class(),
                                step.action.target_summary()
                            ),
                            hint: Some("Click Yes/No or press Ctrl+Alt+Y / Ctrl+Alt+N".to_string()),
                            intent: OverlayIntent::UserQuestion,
                            step_progress: None,
                            targets: Vec::new(),
                            arrows: Vec::new(),
                            animate_typing: false,
                            centered: true,
                            actions: OverlayActions::ConfirmYesNo,
                        },
                    );
                }
                self.pending_approval = Some(PendingApproval {
                    step: *step,
                    fingerprint,
                    responder,
                });
            }
            SessionEvent::TaskFinished {
                final_state,
                turns_executed,
                summary,
                error,
            } => {
                if let Ok(mut slot) = self.pending_approval_slot.lock() {
                    slot.take();
                }
                hide_agent_cursor();
                self.running_cancel = None;
                self.running_control = None;
                self.pending_approval = None;
                self.pending_steer_ack = false;
                self.sync_pause_state(false, false);
                if !self.sticky_overlay_active
                    && let Some(overlay) = &self.active_overlay
                {
                    UiOverlaySink::clear(overlay.as_ref());
                }
                self.stage = final_state.to_string();
                self.turn_label = format_turn_label(turns_executed, self.max_turns);
                let final_display = self.last_turn_display_text.take();
                if let Some(err) = error {
                    if self.hands_free_enabled {
                        let msg = if final_state == TaskState::Cancelled {
                            "Stopped. Ready for your next command.".to_string()
                        } else {
                            ellipsize(&format_user_error(&err), 140)
                        };
                        let st = if final_state == TaskState::Cancelled {
                            if self.hands_free_muted {
                                NotchStatus::Muted
                            } else {
                                NotchStatus::Listening
                            }
                        } else {
                            NotchStatus::Error
                        };
                        self.set_notch(msg, st, true);
                    }
                    self.push_log(format!(
                        "Task FAILED ({turns_executed} turn(s)): {}",
                        ellipsize(&format_user_error(&err), 140)
                    ));
                } else {
                    if self.hands_free_enabled {
                        let msg = final_display
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                let s = summary.trim();
                                (!s.is_empty()).then(|| ellipsize(s, 150))
                            })
                            .unwrap_or_else(|| "Done! Ready for your next command.".to_string());
                        self.set_notch(
                            msg,
                            if self.hands_free_muted {
                                NotchStatus::Muted
                            } else {
                                NotchStatus::Completed
                            },
                            true,
                        );
                    }
                    self.push_log(format!(
                        "Task {final_state} ({turns_executed} turn(s)): {summary}"
                    ));
                }
            }
            SessionEvent::RuntimeWarmed {
                observer,
                executor,
                user_paths_hint,
                memory,
                warnings,
            } => {
                for w in warnings {
                    tracing::warn!("{w}");
                    self.push_log(format!("Warmup warning: {w}"));
                }
                if self.shared_observer.is_none() {
                    self.shared_observer = observer;
                }
                if self.shared_executor.is_none() {
                    self.shared_executor = executor;
                    self.shared_user_paths_hint = user_paths_hint;
                }
                if self.shared_memory.is_none() {
                    self.shared_memory = memory;
                }
            }
            SessionEvent::ProviderModelsLoaded { .. } => {
                // Handled directly by the active frontend (TUI modal or GUI Providers tab).
            }
        }
        None
    }

    /// Launches a full observe -> plan -> authorize -> execute -> verify task on `rt`.
    pub fn start_task_execution(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        instruction: &str,
        session_kind: &'static str,
        ev_tx: Sender<SessionEvent>,
    ) {
        if self.is_busy() {
            return;
        }
        self.task_counter = self.task_counter.saturating_add(1);
        let task_id = TaskId(self.task_counter);
        let control = TaskControl::default();
        let cancel = control.cancel_token().clone();
        self.running_cancel = Some(cancel.clone());
        self.running_control = Some(control.clone());
        self.prepare_active_run(
            "STARTING",
            format!("On it — {}", ellipsize(instruction, 72)),
        );

        let instruction_owned = instruction.to_string();
        let mut cfg_clone = self.active_config.clone();
        cfg_clone.intelligence.vision_enabled = self.vision_enabled;
        let vision_flag = Arc::clone(&self.vision_flag);
        let som_enabled = self.som_enabled;
        let approval_mode = self.approval_mode;
        let cdp_port = self.cdp_port;
        let max_turns = self.max_turns;
        let overlay = match &self.active_overlay {
            Some(existing) => Some(Arc::clone(existing)),
            None => {
                let approval_slot = Arc::clone(&self.pending_approval_slot);
                let overlay_tx = ev_tx.clone();
                let lazy = Arc::new(LazyWindowsUiOverlaySink::with_actions(move |act| {
                    // Respond immediately even while the GUI window is minimized/occluded.
                    match act {
                        OverlayAction::Approve => {
                            if let Ok(mut g) = approval_slot.lock()
                                && let Some(tx) = g.take()
                            {
                                let _ = tx.send(ApprovalDecision::Approve);
                            }
                        }
                        OverlayAction::Deny => {
                            if let Ok(mut g) = approval_slot.lock()
                                && let Some(tx) = g.take()
                            {
                                let _ = tx.send(ApprovalDecision::Deny {
                                    reason: "denied by user via overlay".to_string(),
                                });
                            }
                        }
                        OverlayAction::Dismiss => {}
                    }
                    let _ = overlay_tx.send(SessionEvent::Overlay(act));
                }));
                self.active_overlay = Some(Arc::clone(&lazy));
                Some(lazy)
            }
        };
        let cdp_opt = (cdp_port > 0).then_some(cdp_port);
        let cached_observer = self.shared_observer.clone();
        let cached_executor = self.shared_executor.clone();
        let user_paths_hint = self.shared_user_paths_hint.clone();
        let cached_memory = self.shared_memory.clone();
        let cached_provider = match &self.shared_provider {
            Some(existing) => {
                existing.set_vision_enabled(self.vision_enabled);
                Arc::clone(existing)
            }
            None => {
                self.rebuild_shared_provider(None);
                match &self.shared_provider {
                    Some(arc) => Arc::clone(arc),
                    None => {
                        let _ = ev_tx.send(SessionEvent::TaskFinished {
                            final_state: TaskState::Failed,
                            turns_executed: 0,
                            summary: String::new(),
                            error: Some("intelligence provider failed to initialize".to_string()),
                        });
                        self.running_cancel = None;
                        self.running_control = None;
                        return;
                    }
                }
            }
        };

        rt.spawn(async move {
            let _esc_guard = EscAbortGuard::start({
                let esc_cancel = cancel.clone();
                move || esc_cancel.cancel()
            })
            .ok();
            // Lazily connect COM/UIA off the UI thread so early submits never freeze the GUI.
            let observer = match cached_observer {
                Some(o) => o,
                None => {
                    let vf = Arc::clone(&vision_flag);
                    match tokio::task::spawn_blocking(move || {
                        DesktopLoopObserver::connect_with_vision_flag(cdp_opt, vf)
                            .map(Arc::new)
                            .map_err(Box::new)
                    })
                    .await
                    {
                        Ok(Ok(o)) => o,
                        Ok(Err(err)) => {
                            let _ = ev_tx.send(SessionEvent::TaskFinished {
                                final_state: TaskState::Failed,
                                turns_executed: 0,
                                summary: String::new(),
                                error: Some(err.to_string()),
                            });
                            return;
                        }
                        Err(err) => {
                            let _ = ev_tx.send(SessionEvent::TaskFinished {
                                final_state: TaskState::Failed,
                                turns_executed: 0,
                                summary: String::new(),
                                error: Some(format!("observer init failed: {err}")),
                            });
                            return;
                        }
                    }
                }
            };
            let (executor, effective_paths_hint) = match cached_executor {
                Some(e) => (e, user_paths_hint),
                None => {
                    let roots = cfg_clone.paths.fs_roots.clone();
                    match tokio::task::spawn_blocking(move || {
                        DesktopExecutor::connect_with_user_scope(&roots)
                            .map(|e| {
                                let hint =
                                    e.filesystem_scope().map(|s| s.summary_hint().to_string());
                                (Arc::new(e), hint)
                            })
                            .map_err(Box::new)
                    })
                    .await
                    {
                        Ok(Ok(pair)) => pair,
                        Ok(Err(err)) => {
                            let _ = ev_tx.send(SessionEvent::TaskFinished {
                                final_state: TaskState::Failed,
                                turns_executed: 0,
                                summary: String::new(),
                                error: Some(err.to_string()),
                            });
                            return;
                        }
                        Err(err) => {
                            let _ = ev_tx.send(SessionEvent::TaskFinished {
                                final_state: TaskState::Failed,
                                turns_executed: 0,
                                summary: String::new(),
                                error: Some(format!("executor init failed: {err}")),
                            });
                            return;
                        }
                    }
                }
            };
            let _ = ev_tx.send(SessionEvent::RuntimeWarmed {
                observer: Some(Arc::clone(&observer)),
                executor: Some(Arc::clone(&executor)),
                user_paths_hint: effective_paths_hint.clone(),
                memory: None,
                warnings: Vec::new(),
            });

            let recent_context: Vec<String> = Vec::new();
            let chrome_profile_dir: Option<PathBuf> = cfg_clone
                .paths
                .data_dir
                .as_ref()
                .map(|d| d.join("chrome-profile"))
                .or_else(default_chrome_profile_dir);
            let loop_cfg = AgentLoopConfig {
                max_turns,
                max_uia_elements: 72,
                cdp_port: cdp_opt,
                chrome_profile_dir,
                user_paths_hint: effective_paths_hint,
                som_enabled,
                data_dir: cfg_clone.paths.data_dir.clone(),
                guide_mode: approval_mode == ApprovalMode::Guide,
                stdin_prompts: false,
                interactive_steering: true,
            };

            let started_at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .ok();
            let telemetry_acc =
                Arc::new(std::sync::Mutex::new(seadive_memory::TaskTelemetryRecord {
                    started_at_ms,
                    model_name: Some(cfg_clone.intelligence.model.clone()),
                    ..Default::default()
                }));
            let orchestrator = Orchestrator::default();
            let sink = SinkBridge {
                tx: ev_tx.clone(),
                telemetry: Arc::clone(&telemetry_acc),
            };
            let approver = PolicyApprovalHandler::new(
                approval_mode,
                ChannelApprovalHandler { tx: ev_tx.clone() },
            );

            let report = orchestrator
                .execute_interactive_task_with_overlay(
                    task_id,
                    &instruction_owned,
                    &recent_context,
                    &loop_cfg,
                    observer.as_ref(),
                    cached_provider.as_ref(),
                    executor.as_ref(),
                    Some(&approver),
                    Some(&sink),
                    &control,
                    overlay.as_deref().map(|o| o as &dyn UiOverlaySink),
                )
                .await;

            // Notify UI immediately before persisting history to SQLite.
            let _ = ev_tx.send(SessionEvent::TaskFinished {
                final_state: report.final_state,
                turns_executed: report.turns_executed,
                summary: report.summary.clone(),
                error: report.error.clone(),
            });

            let telemetry_snapshot = telemetry_acc.lock().ok().map(|mut t| {
                t.turns_executed = report.turns_executed;
                t.clone()
            });
            persist_task_execution_with_telemetry(
                cached_memory.as_deref(),
                &cfg_clone,
                session_kind,
                &instruction_owned,
                &report.summary,
                report.final_state,
                &report.audit,
                report.error.as_deref(),
                telemetry_snapshot.as_ref(),
            );
        });
    }

    /// Replays a saved workflow asynchronously with live precondition checks and approvals.
    pub fn start_workflow_replay(
        &mut self,
        rt: &Arc<tokio::runtime::Runtime>,
        workflow_name: &str,
        ev_tx: Sender<SessionEvent>,
    ) {
        if self.is_busy() {
            self.push_log("Finish or stop the active task before replaying a workflow.");
            return;
        }
        let control = TaskControl::default();
        let cancel = control.cancel_token().clone();
        self.running_cancel = Some(cancel.clone());
        self.running_control = Some(control);
        self.prepare_active_run(
            "REPLAYING",
            format!("Replaying {}...", ellipsize(workflow_name, 64)),
        );
        self.push_log(format!("Replaying workflow `{workflow_name}`..."));

        let name = workflow_name.to_string();
        let cfg_clone = self.active_config.clone();
        let approval_mode = self.approval_mode;
        let cached_memory = self.shared_memory.clone();
        let cached_executor = match &self.shared_executor {
            Some(existing) => Arc::clone(existing),
            None => match DesktopExecutor::connect_with_user_scope(&cfg_clone.paths.fs_roots) {
                Ok(e) => {
                    let arc = Arc::new(e);
                    self.shared_executor = Some(Arc::clone(&arc));
                    arc
                }
                Err(err) => {
                    let _ = ev_tx.send(SessionEvent::TaskFinished {
                        final_state: TaskState::Failed,
                        turns_executed: 0,
                        summary: format!("Workflow `{name}` failed"),
                        error: Some(err.to_string()),
                    });
                    self.running_cancel = None;
                    self.running_control = None;
                    return;
                }
            },
        };

        rt.spawn(async move {
            let store_owned;
            let store = match cached_memory.as_deref() {
                Some(m) => m,
                None => match MemoryStore::open(&default_database_path(&cfg_clone)) {
                    Ok(m) => {
                        store_owned = m;
                        &store_owned
                    }
                    Err(err) => {
                        let _ = ev_tx.send(SessionEvent::TaskFinished {
                            final_state: TaskState::Failed,
                            turns_executed: 0,
                            summary: format!("Workflow `{name}` failed"),
                            error: Some(err.to_string()),
                        });
                        return;
                    }
                },
            };
            let ctx = live_precondition_context(true);
            let approver = PolicyApprovalHandler::new(
                approval_mode,
                ChannelApprovalHandler { tx: ev_tx.clone() },
            );
            let orchestrator = Orchestrator::default();
            match orchestrator
                .replay_workflow(
                    store,
                    &name,
                    &ctx,
                    cached_executor.as_ref(),
                    Some(&approver),
                    &cancel,
                )
                .await
            {
                Ok(rep) => {
                    let _ = ev_tx.send(SessionEvent::TaskFinished {
                        final_state: rep.final_state,
                        turns_executed: 1,
                        summary: format!("Replayed workflow `{name}`"),
                        error: rep.error,
                    });
                }
                Err(err) => {
                    let _ = ev_tx.send(SessionEvent::TaskFinished {
                        final_state: TaskState::Failed,
                        turns_executed: 0,
                        summary: format!("Workflow `{name}` replay error"),
                        error: Some(err.to_string()),
                    });
                }
            }
        });
    }
}

/// Resolves the persisted approval mode from `config.toml`, falling back to `Confirm`.
#[must_use]
pub fn resolve_saved_approval_mode(config: &AppConfig) -> ApprovalMode {
    config
        .preferences
        .approval_mode
        .as_deref()
        .and_then(|raw| raw.parse::<ApprovalMode>().ok())
        .unwrap_or(ApprovalMode::Confirm)
}

/// Formats turn progress for header/status bars.
#[must_use]
pub fn format_turn_label(turn: usize, max_turns: usize) -> String {
    if max_turns == 0 {
        format!("{turn} turns")
    } else {
        format!("{turn}/{max_turns}")
    }
}

/// Plain-English description of an [`ApprovalMode`].
#[must_use]
pub const fn approval_mode_description(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Confirm => {
            "Confirm (Y/N) — asks Y/N for modifying, browser, and file/process actions"
        }
        ApprovalMode::AutoUi => {
            "Auto-UI (Safe Sys) — runs UI & browser steps automatically; asks Y/N only for file/process actions"
        }
        ApprovalMode::FullAuto => {
            "Full-Auto — executes all validated actions without Y/N prompts (validation, scope & F5 stop active)"
        }
        ApprovalMode::Guide => {
            "Guide (Show Me) — animates step highlights & arrows on screen without clicking or typing"
        }
    }
}

/// Records `cmd` in `state.command_history` (deduping consecutive identical commands, capped at 50).
pub fn record_command_history(state: &mut SessionState, cmd: &str) {
    if state.command_history.last().is_some_and(|last| last == cmd) {
        return;
    }
    state.command_history.push(cmd.to_string());
    if state.command_history.len() > 50 {
        state.command_history.remove(0);
    }
}

/// Steps backward through `state.command_history`.
pub fn recall_history_prev(state: &mut SessionState) {
    if state.command_history.is_empty() {
        return;
    }
    let next_idx = match state.history_cursor {
        Some(idx) => idx.saturating_sub(1),
        None => state.command_history.len() - 1,
    };
    state.history_cursor = Some(next_idx);
    state.input = state.command_history[next_idx].clone();
}

/// Steps forward through `state.command_history`, clearing input past the newest entry.
pub fn recall_history_next(state: &mut SessionState) {
    let Some(idx) = state.history_cursor else {
        return;
    };
    if idx + 1 < state.command_history.len() {
        let next = idx + 1;
        state.history_cursor = Some(next);
        state.input = state.command_history[next].clone();
    } else {
        state.history_cursor = None;
        state.input.clear();
    }
}

/// Truncates `text` cleanly on a UTF-8 char boundary with an ASCII ellipsis.
#[must_use]
pub fn ellipsize(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((idx, _)) => {
            let mut out = String::with_capacity(idx + 3);
            out.push_str(&text[..idx]);
            out.push_str("...");
            out
        }
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_state() -> SessionState {
        SessionState::new(
            &AppConfig::default(),
            Some("sk-test"),
            9222,
            10,
            false,
            ApprovalMode::Confirm,
        )
    }

    #[test]
    fn voice_error_while_hands_free_runtime_active_keeps_hands_free_stage() {
        let mut state = test_state();
        state.hands_free_enabled = true;
        state.hands_free_gen = 1;
        state.hands_free_runtime = Some(HandsFreeRuntime::dummy_for_test().0);
        state.stage = "HANDS-FREE (EN)".to_string();

        let _ = state.apply_event(SessionEvent::VoiceError {
            error: "Silero VAD inference failed repeatedly: boom".to_string(),
            hands_free_gen: Some(1),
        });
        assert!(state.hands_free_enabled);
        assert_eq!(state.stage, "HANDS-FREE (EN)");
        assert_eq!(state.notch_status, NotchStatus::Error);
    }

    #[test]
    fn stale_hands_free_generation_events_are_ignored() {
        let mut state = test_state();
        state.hands_free_enabled = true;
        state.hands_free_gen = 3;
        state.hands_free_runtime = None;
        state.stage = "LOADING HANDS-FREE".to_string();
        state.set_notch("Starting Hands-Free...", NotchStatus::Thinking, false);

        let stale_err = SessionEvent::VoiceError {
            error: "old gen failure".to_string(),
            hands_free_gen: Some(1),
        };
        assert!(state.is_stale_hands_free_event(&stale_err));
        let _ = state.apply_event(stale_err);
        assert!(state.hands_free_enabled);
        assert_eq!(state.stage, "LOADING HANDS-FREE");
        assert_eq!(state.notch_text, "Starting Hands-Free...");

        let stale_tx = SessionEvent::VoiceTranscript {
            text: "open notepad".to_string(),
            audio_duration_ms: 500,
            inference_ms: 20,
            load_ms: None,
            hands_free_gen: Some(1),
        };
        assert!(state.is_stale_hands_free_event(&stale_tx));
        assert!(state.apply_event(stale_tx).is_none());

        let stale_speech = SessionEvent::HandsFreeSpeechStarted { generation: 1 };
        assert!(state.is_stale_hands_free_event(&stale_speech));
        assert!(state.apply_event(stale_speech).is_none());
        assert_eq!(state.stage, "LOADING HANDS-FREE");

        let stale_silence = SessionEvent::VoiceSilence {
            audio_duration_ms: 300,
            inference_ms: 10,
            load_ms: None,
            hands_free_gen: Some(1),
        };
        assert!(state.is_stale_hands_free_event(&stale_silence));
        assert!(state.apply_event(stale_silence).is_none());
    }

    #[test]
    fn toggle_and_resume_pause_keep_hands_free_runtime_and_notch_in_sync() {
        let mut state = test_state();
        let (rt, _muted_flag, paused_flag) = HandsFreeRuntime::dummy_for_test();
        let ctrl = TaskControl::default();
        state.hands_free_enabled = true;
        state.hands_free_gen = 1;
        state.hands_free_runtime = Some(rt);
        state.running_cancel = Some(ctrl.cancel_token().clone());
        state.running_control = Some(ctrl.clone());
        state.last_turn_display_text = Some("Checking your inbox...".to_string());

        assert_eq!(state.toggle_task_pause("Paused.", "Resumed."), Some(true));
        assert!(ctrl.is_paused());
        assert!(state.hands_free_paused);
        assert!(paused_flag.load(Ordering::SeqCst));
        assert_eq!(state.notch_status, NotchStatus::Paused);

        assert!(state.resume_paused_task("Resumed."));
        assert!(!ctrl.is_paused());
        assert!(!state.hands_free_paused);
        assert!(!paused_flag.load(Ordering::SeqCst));
        assert_eq!(state.notch_status, NotchStatus::Acting);
        assert_eq!(state.notch_text, "Checking your inbox...");

        // Starting a new workflow replay clears prior display text and unpauses runtime.
        let _ = state.toggle_task_pause("Paused.", "Resumed.");
        assert!(paused_flag.load(Ordering::SeqCst));
        state.prepare_active_run("REPLAYING", "Replaying daily...".to_string());
        assert!(!state.hands_free_paused);
        assert!(!paused_flag.load(Ordering::SeqCst));
        assert!(state.last_turn_display_text.is_none());
        assert_eq!(state.notch_text, "Replaying daily...");
        assert_eq!(state.notch_status, NotchStatus::Thinking);
    }

    #[test]
    fn mute_during_voice_auto_pause_preserves_steering_draft_and_unmute_keeps_paused_notch() {
        let mut state = test_state();
        let ctrl = TaskControl::default();
        state.hands_free_enabled = true;
        state.hands_free_gen = 1;
        state.running_cancel = Some(ctrl.cancel_token().clone());
        state.running_control = Some(ctrl.clone());

        let _ = state.apply_event(SessionEvent::HandsFreeSpeechStarted { generation: 1 });
        assert!(ctrl.is_paused());
        assert!(state.voice_auto_paused);

        // User starts typing a steering draft before clicking Mute.
        state.input = "save to desktop".to_string();
        let _ = state.apply_event(SessionEvent::Notch(NotchAction::ToggleMute));
        assert!(state.hands_free_muted);
        assert!(
            ctrl.is_paused(),
            "muting must not resume task while user has a steering draft"
        );
        assert!(!state.voice_auto_paused);
        assert_eq!(state.stage, "PAUSED (STEERING)");

        // Unmuting while task is still paused must show Paused, not Acting.
        let _ = state.apply_event(SessionEvent::Notch(NotchAction::ToggleMute));
        assert!(!state.hands_free_muted);
        assert_eq!(state.notch_status, NotchStatus::Paused);
    }

    #[test]
    fn stopping_hands_free_resumes_voice_auto_paused_task_or_preserves_steering_draft() {
        let mut state = test_state();
        let ctrl = TaskControl::default();
        state.hands_free_enabled = true;
        state.hands_free_gen = 1;
        state.running_cancel = Some(ctrl.cancel_token().clone());
        state.running_control = Some(ctrl.clone());
        state.last_turn_display_text = Some("Working...".to_string());

        let _ = state.apply_event(SessionEvent::HandsFreeSpeechStarted { generation: 1 });
        assert!(ctrl.is_paused());
        assert!(state.voice_auto_paused);
        state.stop_hands_free();
        assert!(!state.hands_free_enabled);
        assert!(
            !ctrl.is_paused(),
            "stopping Hands-Free must resume a task auto-paused by speech onset"
        );
        assert!(!state.voice_auto_paused);
        assert_eq!(state.stage, "EXECUTING");

        // With an unfinished steering draft, keep the task paused for explicit steering.
        let mut draft_state = test_state();
        let draft_ctrl = TaskControl::default();
        draft_state.hands_free_enabled = true;
        draft_state.hands_free_gen = 1;
        draft_state.running_cancel = Some(draft_ctrl.cancel_token().clone());
        draft_state.running_control = Some(draft_ctrl.clone());
        let _ = draft_state.apply_event(SessionEvent::HandsFreeSpeechStarted { generation: 1 });
        draft_state.input = "save to desktop".to_string();
        draft_state.stop_hands_free();
        assert!(draft_ctrl.is_paused());
        assert!(!draft_state.voice_auto_paused);
        assert_eq!(draft_state.stage, "PAUSED (STEERING)");
    }

    #[test]
    fn hands_free_started_keeps_paused_task_and_voice_pause_in_sync() {
        let mut state = test_state();
        let (rt, _muted_flag, paused_flag) = HandsFreeRuntime::dummy_for_test();
        let ctrl = TaskControl::default();
        ctrl.pause();
        state.hands_free_enabled = true;
        state.hands_free_gen = 1;
        state.running_cancel = Some(ctrl.cancel_token().clone());
        state.running_control = Some(ctrl.clone());
        state.stage = "PAUSED".to_string();
        state.set_notch("Paused.", NotchStatus::Paused, false);

        let _ = state.apply_event(SessionEvent::HandsFreeStarted {
            generation: 1,
            runtime: Box::new(rt),
        });
        assert!(ctrl.is_paused());
        assert_eq!(state.stage, "PAUSED");
        assert_eq!(state.notch_status, NotchStatus::Paused);
        assert!(!state.voice_auto_paused);
        assert!(!paused_flag.load(Ordering::SeqCst));

        // Speech onset racing with startup must keep the task paused and show Listening.
        let mut racing = test_state();
        let (rt2, _muted2, _paused2) = HandsFreeRuntime::dummy_for_test();
        let ctrl2 = TaskControl::default();
        racing.hands_free_enabled = true;
        racing.hands_free_gen = 2;
        racing.running_cancel = Some(ctrl2.cancel_token().clone());
        racing.running_control = Some(ctrl2.clone());
        racing.stage = "LOADING HANDS-FREE".to_string();
        let _ = racing.apply_event(SessionEvent::HandsFreeSpeechStarted { generation: 2 });
        assert!(ctrl2.is_paused());
        assert_eq!(racing.stage, "PAUSED (VOICE)");
        let _ = racing.apply_event(SessionEvent::HandsFreeStarted {
            generation: 2,
            runtime: Box::new(rt2),
        });
        assert!(ctrl2.is_paused());
        assert!(racing.voice_auto_paused);
        assert_eq!(racing.stage, "PAUSED (VOICE)");
        assert_eq!(racing.notch_status, NotchStatus::Hearing);
        assert_eq!(racing.notch_text, "Listening to you...");
    }

    #[test]
    fn f2_while_hands_free_is_still_loading_reports_starting_not_active() {
        let mut state = test_state();
        state.hands_free_enabled = true;
        state.hands_free_runtime = None;
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(r) => Arc::new(r),
            Err(e) => panic!("runtime failed: {e}"),
        };
        let (tx, _rx) = mpsc::channel();
        crate::voice::toggle_voice_capture(&rt, &mut state, tx);
        let last = state.logs.back().map_or("", String::as_str);
        assert!(
            last.to_ascii_lowercase().contains("still starting"),
            "unexpected F2 log while loading: {last}"
        );
    }

    #[test]
    fn context_steer_updates_notch_display_text_so_planning_does_not_revert() {
        let mut state = test_state();
        let ctrl = TaskControl::default();
        state.hands_free_enabled = true;
        state.hands_free_gen = 1;
        state.running_cancel = Some(ctrl.cancel_token().clone());
        state.running_control = Some(ctrl);
        let _ = state.apply_event(SessionEvent::Agent(AgentEvent::Planned {
            turn: 1,
            done: false,
            summary: "Opening Chrome".to_string(),
            display_text: Some("Opening Chrome now...".to_string()),
            step_count: 1,
            model_latency_ms: 100,
        }));
        assert_eq!(state.notch_text, "Opening Chrome now...");

        assert!(state.apply_mid_flight_steering("use Microsoft Edge instead"));
        assert!(
            state.notch_text.contains("use Microsoft Edge instead"),
            "notch should show steer confirmation, got {:?}",
            state.notch_text
        );

        let _ = state.apply_event(SessionEvent::Agent(AgentEvent::Planning { turn: 2 }));
        assert!(
            state.notch_text.contains("use Microsoft Edge instead"),
            "Planning must not revert notch back to previous turn display_text, got {:?}",
            state.notch_text
        );

        // Stale Planned event queued before the loop consumed steering must be ignored.
        let _ = state.apply_event(SessionEvent::Agent(AgentEvent::Planned {
            turn: 1,
            done: false,
            summary: "Still opening Chrome".to_string(),
            display_text: Some("Still opening Chrome...".to_string()),
            step_count: 1,
            model_latency_ms: 90,
        }));
        assert!(
            state.notch_text.contains("use Microsoft Edge instead"),
            "stale Planned must not overwrite steer text, got {:?}",
            state.notch_text
        );

        // Once the loop acknowledges steering, subsequent Planned events update the notch normally.
        let _ = state.apply_event(SessionEvent::Agent(AgentEvent::Steered {
            note: "use Microsoft Edge instead".to_string(),
        }));
        assert!(!state.pending_steer_ack);
        let _ = state.apply_event(SessionEvent::Agent(AgentEvent::Planned {
            turn: 2,
            done: false,
            summary: "Opening Edge".to_string(),
            display_text: Some("Switching to Microsoft Edge...".to_string()),
            step_count: 1,
            model_latency_ms: 85,
        }));
        assert_eq!(state.notch_text, "Switching to Microsoft Edge...");
    }
}
