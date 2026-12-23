#![forbid(unsafe_code)]
//! Hybrid intelligence provider abstraction, context minimization, validation, and cloud adapters.

pub mod canvas;
pub mod catalog;
pub mod context;
pub mod error;
pub mod mock;
pub mod parser;
pub mod preprocess;
pub mod provider;
pub mod schema;
pub mod som;
pub mod steering;
pub mod stt;
pub mod stt_bias;
pub mod stt_dsp;
pub mod vad;

pub use canvas::{
    CompiledStroke, InkChangeSummary, StrokeRenderReport, compile_canvas_strokes_to_screen,
    compute_ink_change_summary, describe_compiled_strokes, detect_blank_canvas_rect,
    verify_strokes_against_pixels,
};
pub use catalog::{
    ANTHROPIC_API_VERSION, ListedModel, POPULAR_PROVIDERS, ProviderPreset,
    custom_credential_target, fetch_compatible_models, find_provider_preset,
    parse_compatible_models_response, preset_for_base_url,
};

pub use context::{
    CompactBrowserContext, CompactBrowserElement, CompactContext, CompactElement, CompactSomMark,
    CompactWindow, ElementAnchorState, EncodedFrameImage, assign_unified_element_ids,
    build_compact_context, build_compact_context_with_analysis, downscale_frame_for_vlm,
    encode_frame_png_bytes, encode_frame_png_data_url, format_compact_prompt_context,
};
pub use error::IntelligenceError;
pub use mock::MockProvider;
pub use parser::{
    AgentPlan, Interpretation, RecoveryPlan, StreamingStepsScanner, Transcript, TurnPlan,
    parse_and_validate_interpretation, parse_and_validate_plan, parse_and_validate_recovery,
    parse_and_validate_transcript, parse_and_validate_turn_plan,
};
pub use preprocess::{
    AnnotationStyle, ControlTypeHint, FastPathIntent, ObservationPlan, PreMatchedTarget,
    PreResolvedApp, PreResolvedBrowser, PromptAnalysis, PromptAppIntent, PromptBrowserIntent,
    PromptPreprocessResult, SpatialRegion, TargetPhraseSpec, TaskClass, WindowControlKind,
    analyze_prompt, ground_prompt, preprocess_prompt, score_element_relevance,
};
pub use provider::{
    CredentialSource, IntelligenceProvider, OpenAiProvider, RecoveryContext, TurnUsage,
    apply_gemini_sse_data_line, apply_prefix_cache_key, apply_thinking_params,
    build_gemini_native_request_body, gemini_native_cooldown_for_status,
    resolve_effective_thinking_mode, supported_thinking_modes,
};
pub use schema::{StructuredSchemaKind, ToolGateFlags, turn_plan_response_format_gated};
pub use som::{
    DEFAULT_MAX_SOM_MARKS, ICON_DETECT_MIN_BYTES, ICON_DETECT_MODEL_DIR_NAME,
    ICON_DETECT_MODEL_DOWNLOAD_URL, ICON_DETECT_MODEL_FILENAME, IconCandidate, IconDetectSession,
    LetterboxSpec, SomTextRegion, UiSection, apply_som_grounding, apply_som_grounding_with_icons,
    apply_som_grounding_with_memory, classify_icon_geometry, compute_icon_dhash,
    compute_som_grounding_on_frame, compute_som_grounding_with_memory,
    decode_yolov8_icon_detections, default_icon_detect_model_path, detect_edge_contrast_icons,
    detect_edge_contrast_icons_with_ocr, download_icon_detect_model, fuse_som_marks,
    is_valid_model_file, letterbox_bgra_to_640_nchw, paint_som_marks, paint_som_marks_in_place,
    paint_som_marks_scaled_in_place, paint_vision_telemetry_grid_in_place,
    paint_vision_telemetry_grid_scaled_in_place, resolve_icon_detect_model_path,
    segment_ui_sections,
};
pub use steering::{SteeringCommand, parse_steering_command};
pub use stt::{
    LocalMoonshineStt, LocalTranscriptionStats, MOONSHINE_MEDIUM_DOWNLOAD_URL,
    MOONSHINE_MEDIUM_MODEL_DIR_NAME, MOONSHINE_SMALL_DOWNLOAD_URL, MOONSHINE_SMALL_MODEL_DIR_NAME,
    ModelBytes, ModelBytesLoader, MoonshineModelTier, MoonshineStreamSession, OrtHardwareHint,
    WavDecodeResult, configure_model_bytes_loader, configure_ort_hardware_hint,
    configure_ort_hardware_hint_ex, decode_pcm16_wav_to_f32, default_moonshine_model_dir,
    default_moonshine_model_dir_for_tier, download_moonshine_medium_model,
    download_moonshine_model_for_tier, evict_moonshine_engine_cache, measured_decoder_ms_per_token,
    missing_moonshine_model_files, recommended_cpu_threads, recommended_decoder_threads,
    resolve_moonshine_model_dir, resolve_moonshine_model_dir_with_override,
    set_measured_decoder_ms_per_token,
};
pub use stt_bias::{
    DEFAULT_KEYTERM_BIAS, DEFAULT_STEERING_BIAS_TERMS, KEYTERM_MARGIN_GATE, KeytermTrie,
    build_keyterm_trie_with_encoder, collect_bias_phrases,
};
pub use stt_dsp::{
    SpeakerRmsEma, SpeechAgc, detect_ngram_repetition, slice_peak, slice_rms, speech_token_budget,
};
pub use vad::{
    SILERO_VAD_DOWNLOAD_URL, SILERO_VAD_MIN_BYTES, SILERO_VAD_MODEL_DIR_NAME,
    SILERO_VAD_MODEL_FILENAME, SILERO_VAD_SHA256, SileroVadSession, VAD_CHUNK_SAMPLES, VadEvent,
    VoiceActivityTracker, default_silero_vad_model_path, download_silero_vad_model,
    resolve_silero_vad_model_path,
};
