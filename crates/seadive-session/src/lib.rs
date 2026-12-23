#![forbid(unsafe_code)]
//! UI-agnostic runtime session controller, provider/credential management, voice/hands-free
//! pipeline, diagnostics, and persistence shared identically by `seadive` (CLI/TUI) and
//! `seadive-gui` (native desktop GUI).

pub mod controller;
pub mod diagnostics;
pub mod hw_profile;
pub mod key_store;
pub mod providers;
pub mod updater;
pub mod voice;

pub use controller::{
    MAX_LOG_LINES, PendingApproval, SessionEvent, SessionState, approval_mode_description,
    ellipsize, format_turn_label, recall_history_next, recall_history_prev, record_command_history,
    resolve_saved_approval_mode,
};
pub use diagnostics::{
    AskReport, BenchmarkReport, DoctorReport, DoctorSourceInfo, LatencyStats, ResourceMetrics,
    VisionStatusReport, VoiceStatusReport, VoiceTranscribeReport, build_doctor_report,
    build_vision_status_report, build_voice_status_report, format_user_error,
    persist_task_execution, run_native_benchmarks, transcribe_wav_file,
};
pub use hw_profile::{HardwareProfile, default_hw_profile_path, load_hw_profile, save_hw_profile};
pub use key_store::{
    KeyStoreError, ProviderKeyMeta, add_provider_key, clear_provider_keys, delete_provider_key,
    list_enabled_api_keys, list_provider_keys, mask_api_key, move_provider_key,
    rename_provider_key, resolve_keys_path, set_provider_key_enabled,
};
pub use providers::{
    EnvCredResolver, ModelsTarget, ProviderSummary, ProviderTarget, active_provider_display_name,
    add_custom_provider_in_config, add_custom_provider_in_config_at, build_provider_summaries,
    build_provider_summaries_at, collect_provider_env_keys, contains_ascii_ignore_case,
    credential_status, credential_status_at, delete_credential, delete_credential_at,
    fetch_models_for_target, fetch_models_for_target_at, filter_listed_models,
    remove_custom_provider_in_config, remove_custom_provider_in_config_at,
    resolve_credential_target_arg, resolve_env_key_for_provider, resolve_key_for_provider,
    resolve_keys_for_provider_at, resolve_models_target, store_credential, store_credential_at,
    switch_provider_in_config,
};
pub use updater::{
    GITHUB_REPO, LATEST_RELEASE_URL, ReleaseAssetInfo, ReleaseCheckResult, UpdateInstallReport,
    check_latest_release, cleanup_old_update_artifacts, install_release_update, is_newer_version,
    parse_semver, parse_sha256sums, sha256_hex, spawn_restarted_app, sync_current_install_version,
};
pub use voice::{
    HandsFreeRuntime, drop_hands_free_async, prepare_moonshine_model, toggle_hands_free_mode,
    toggle_voice_capture,
};
