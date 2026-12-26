#![forbid(unsafe_code)]
//! Shared domain models, layered configuration, and typed errors for Seadive.

pub mod config;
pub mod desktop;
pub mod error;
pub mod hash;
pub mod task;

pub use config::{
    AppConfig, CliOverrides, ConfigSource, CustomProviderProfile, IntelligenceConfig, LoadedConfig,
    LogFormat, LogLevel, LoggingConfig, ParsedUrl, PathsConfig, PreferencesConfig, ProviderKind,
    ThinkingMode, default_config_path, extract_url_host, is_allowed_provider_url, is_loopback_host,
    is_loopback_provider_url, is_secret_key_name, is_valid_http_url, load_config,
    load_config_from_env, parse_url_authority, save_config,
};
pub use desktop::{
    CapturedFrame, Rect, ScreenPoint, UiElementInfo, UiQuery, UiTargetRef, UiTreeNode,
    VirtualScreenBounds, WindowId, WindowInfo, WindowPoint, normalize_virtual_desktop_point,
    resolve_window_relative_point, scale_for_dpi,
};
pub use error::{ConfigError, CoreError, DesktopError};
pub use hash::sha256_hex;
pub use task::{
    ActionId, ActionKind, ActionStep, ActionTarget, AnnotationColor, AnnotationMode,
    AnnotationShape, ArrowHeadStyle, CanvasPrimitive, FailureClass, MAX_SPOTLIGHT_OPACITY_BPS,
    MouseButtonKind, OverlayAnchor, OverlayAnimation, OverlaySpotlight, PermissionClass,
    ScreenAnnotation, SpotlightCutout, SpotlightShape, TaskId, TaskState, VerificationSpec,
    WindowArrangeKind, parse_hex_color,
};
