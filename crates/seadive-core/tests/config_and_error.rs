#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use seadive_core::{
    AppConfig, CliOverrides, ConfigError, CoreError, LogFormat, LogLevel, load_config,
};

fn temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seadive_test_{name}_{nanos}"));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

#[test]
fn defaults_when_no_file_or_overrides() {
    let loaded = load_config(None, false, |_| None, &CliOverrides::default())
        .expect("defaults should load cleanly");
    assert_eq!(loaded.config, AppConfig::default());
    assert_eq!(loaded.config.logging.level, LogLevel::Info);
    assert_eq!(loaded.config.logging.format, LogFormat::Compact);
    assert_eq!(loaded.config.intelligence.timeout_ms, 120_000);
    assert!(!loaded.source.config_file_loaded);
}

#[test]
fn explicit_missing_config_file_fails() {
    let missing = PathBuf::from(r"Z:\definitely_missing_seadive_path\config.toml");
    let err = load_config(Some(&missing), true, |_| None, &CliOverrides::default())
        .expect_err("explicit missing config must fail");
    assert!(matches!(err, ConfigError::FileNotFound { .. }));
}

#[test]
fn implicit_missing_default_config_file_uses_defaults() {
    let missing = PathBuf::from(r"Z:\definitely_missing_seadive_path\config.toml");
    let loaded = load_config(Some(&missing), false, |_| None, &CliOverrides::default())
        .expect("implicit missing default config should fall back to defaults");
    assert!(!loaded.source.config_file_loaded);
    assert_eq!(loaded.config, AppConfig::default());
}

#[test]
fn layered_precedence_file_then_env_then_cli() {
    let dir = temp_dir("precedence");
    let cfg_path = dir.join("config.toml");
    std::fs::write(
        &cfg_path,
        "[logging]\nlevel = \"warn\"\nformat = \"pretty\"\n[paths]\ndata_dir = \"D:/SeadiveData\"\n",
    )
    .expect("write config");

    let env = HashMap::from([
        ("SEADIVE_LOG_LEVEL", "debug".to_string()),
        ("SEADIVE_LOG_FORMAT", "json".to_string()),
    ]);
    let cli = CliOverrides {
        log_level: Some(LogLevel::Trace),
        log_format: None,
        data_dir: None,
    };

    let loaded = load_config(Some(&cfg_path), true, |k| env.get(k).cloned(), &cli)
        .expect("layered config should load");

    assert!(loaded.source.config_file_loaded);
    assert_eq!(loaded.config.logging.level, LogLevel::Trace);
    assert_eq!(loaded.config.logging.format, LogFormat::Json);
    assert_eq!(
        loaded.config.paths.data_dir,
        Some(PathBuf::from("D:/SeadiveData"))
    );

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn preferences_and_thinking_mode_roundtrip_and_validate() {
    let dir = temp_dir("prefs_thinking");
    let cfg_path = dir.join("config.toml");

    let mut cfg = AppConfig::default();
    assert!(cfg.preferences.auto_check_updates);
    assert_eq!(cfg.preferences.approval_mode, None);
    assert_eq!(
        cfg.intelligence.thinking_mode,
        seadive_core::ThinkingMode::Auto
    );

    cfg.preferences.approval_mode = Some("auto-ui".to_string());
    cfg.preferences.auto_check_updates = false;
    cfg.intelligence.thinking_mode = seadive_core::ThinkingMode::High;
    seadive_core::save_config(&cfg_path, &cfg).expect("save config with prefs");

    let reloaded = load_config(Some(&cfg_path), true, |_| None, &CliOverrides::default())
        .expect("reload config");
    assert_eq!(
        reloaded.config.preferences.approval_mode.as_deref(),
        Some("auto-ui")
    );
    assert!(!reloaded.config.preferences.auto_check_updates);
    assert_eq!(
        reloaded.config.intelligence.thinking_mode,
        seadive_core::ThinkingMode::High
    );

    let mut bad = cfg;
    bad.preferences.approval_mode = Some("yolo".to_string());
    assert!(bad.validate().is_err());

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rejects_secrets_and_unknown_keys_in_config_file() {
    let dir = temp_dir("secret");
    let cfg_path = dir.join("config.toml");
    std::fs::write(&cfg_path, "[auth]\napi_key = \"sk-secret\"\n").expect("write config");

    let err = load_config(Some(&cfg_path), true, |_| None, &CliOverrides::default())
        .expect_err("secret key must be rejected");
    assert!(matches!(err, ConfigError::SecretInConfig { .. }));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rejects_invalid_env_override_without_silent_fallback() {
    let env = HashMap::from([("SEADIVE_LOG_LEVEL", "verbose".to_string())]);
    let err = load_config(
        None,
        false,
        |k| env.get(k).cloned(),
        &CliOverrides::default(),
    )
    .expect_err("invalid env var must error");
    assert!(matches!(
        err,
        ConfigError::InvalidEnv {
            name: "SEADIVE_LOG_LEVEL",
            ..
        }
    ));
}

#[test]
fn rejects_blank_data_dir_in_validation() {
    let env = HashMap::from([("SEADIVE_DATA_DIR", "   ".to_string())]);
    let err = load_config(
        None,
        false,
        |k| env.get(k).cloned(),
        &CliOverrides::default(),
    )
    .expect_err("blank data_dir must fail validation");
    assert!(matches!(
        err,
        ConfigError::Validation {
            field: "paths.data_dir",
            ..
        }
    ));
}

#[test]
fn core_error_wraps_config_error() {
    let cfg_err = ConfigError::Validation {
        field: "logging.level",
        reason: "bad".to_string(),
    };
    let core_err: CoreError = cfg_err.into();
    assert!(core_err.to_string().contains("logging.level"));
}

#[test]
fn rejects_unknown_non_secret_key_and_invalid_toml() {
    let dir = temp_dir("unknown_key");
    let unknown_path = dir.join("unknown.toml");
    std::fs::write(&unknown_path, "[logging]\nnonsense = 123\n").expect("write unknown");
    let err = load_config(
        Some(&unknown_path),
        true,
        |_| None,
        &CliOverrides::default(),
    )
    .expect_err("unknown field must be rejected");
    assert!(matches!(err, ConfigError::InvalidToml { .. }));

    let bad_path = dir.join("bad.toml");
    std::fs::write(&bad_path, "[logging\nlevel = \"info\"").expect("write bad toml");
    let err = load_config(Some(&bad_path), true, |_| None, &CliOverrides::default())
        .expect_err("malformed TOML must be rejected");
    assert!(matches!(err, ConfigError::InvalidToml { .. }));

    let fs_cfg = dir.join("fs_roots.toml");
    std::fs::write(&fs_cfg, "[paths]\nfs_roots = [\"D:/Projects\"]\n").expect("write fs_roots");
    let loaded_fs = load_config(Some(&fs_cfg), true, |_| None, &CliOverrides::default())
        .expect("fs_roots config loads");
    assert_eq!(
        loaded_fs.config.paths.fs_roots,
        vec![PathBuf::from("D:/Projects")]
    );

    let blank_fs = dir.join("blank_fs.toml");
    std::fs::write(&blank_fs, "[paths]\nfs_roots = [\"   \"]\n").expect("write blank fs");
    let err_fs = load_config(Some(&blank_fs), true, |_| None, &CliOverrides::default())
        .expect_err("blank fs_roots entry must fail");
    assert!(matches!(
        err_fs,
        ConfigError::Validation {
            field: "paths.fs_roots",
            ..
        }
    ));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn provider_base_url_restricts_plain_http_strictly_to_loopback_hosts() {
    use seadive_core::IntelligenceConfig;

    let valid = [
        "https://api.openai.com/v1",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "http://localhost:8080/v1",
        "http://127.0.0.1:1234/v1",
        "http://[::1]:8080/v1",
    ];
    for url in valid {
        let cfg = AppConfig {
            intelligence: IntelligenceConfig {
                base_url: url.to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(cfg.validate().is_ok(), "expected valid base_url: {url}");
    }

    let invalid = [
        "http://localhost.evil.example/v1",
        "http://127.0.0.1.evil.example/v1",
        "http://localhost@evil.example/v1",
        "http://[::1]@evil.example/v1",
        "http://localhost\\@evil.example/v1",
        "http://localhost:badport/v1",
        "ftp://localhost/v1",
        "https://",
        "https://api .openai.com/v1",
    ];
    for url in invalid {
        let cfg = AppConfig {
            intelligence: IntelligenceConfig {
                base_url: url.to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            cfg.validate().is_err(),
            "expected invalid base_url: {url:?}"
        );
    }
}

#[test]
fn custom_providers_and_save_config_round_trip_and_validate() {
    use seadive_core::{
        CustomProviderProfile, IntelligenceConfig, is_loopback_provider_url, save_config,
    };

    assert!(is_loopback_provider_url("http://localhost:11434/v1"));
    assert!(is_loopback_provider_url("http://127.0.0.1:1234/v1"));
    assert!(is_loopback_provider_url("http://[::1]:8080/v1"));
    assert!(!is_loopback_provider_url("https://api.openai.com/v1"));
    assert!(!is_loopback_provider_url("http://localhost.evil.com/v1"));

    let dir = temp_dir("custom_providers");
    let cfg_path = dir.join("nested").join("config.toml");
    let cfg = AppConfig {
        intelligence: IntelligenceConfig {
            preset: Some("LM Studio".to_string()),
            model: "qwen2.5-coder-7b".to_string(),
            base_url: "http://127.0.0.1:1234/v1".to_string(),
            auth_optional: true,
            credential_target: "Seadive/Custom/lm-studio/api_key".to_string(),
            custom_providers: vec![CustomProviderProfile {
                name: "LM Studio".to_string(),
                base_url: "http://127.0.0.1:1234/v1".to_string(),
                credential_target: "Seadive/Custom/lm-studio/api_key".to_string(),
                auth_optional: true,
                default_model: Some("qwen2.5-coder-7b".to_string()),
            }],
            ..Default::default()
        },
        ..Default::default()
    };

    save_config(&cfg_path, &cfg).expect("save_config must persist valid config");
    let saved_raw = std::fs::read_to_string(&cfg_path).expect("read saved config");
    assert!(
        !saved_raw.contains("timeout_ms"),
        "default timeout_ms should not be pinned into config.toml"
    );
    let loaded = load_config(Some(&cfg_path), true, |_| None, &CliOverrides::default())
        .expect("saved config must reload cleanly");
    assert_eq!(loaded.config, cfg);

    // Explicit non-default timeout_ms must still persist and reload cleanly.
    let mut custom_timeout_cfg = cfg.clone();
    custom_timeout_cfg.intelligence.timeout_ms = 90_000;
    save_config(&cfg_path, &custom_timeout_cfg).expect("save_config with custom timeout");
    let reloaded_timeout = load_config(Some(&cfg_path), true, |_| None, &CliOverrides::default())
        .expect("reload custom timeout config");
    assert_eq!(reloaded_timeout.config.intelligence.timeout_ms, 90_000);

    // Reject duplicate custom provider names (case-insensitive) and unsafe HTTP URLs.
    let mut dup_cfg = cfg.clone();
    dup_cfg
        .intelligence
        .custom_providers
        .push(CustomProviderProfile {
            name: "lm studio".to_string(),
            base_url: "https://example.com/v1".to_string(),
            credential_target: "Seadive/Custom/dup/api_key".to_string(),
            auth_optional: false,
            default_model: None,
        });
    assert!(matches!(
        dup_cfg.validate(),
        Err(ConfigError::Validation {
            field: "intelligence.custom_providers",
            ..
        })
    ));

    let mut bad_url_cfg = cfg;
    bad_url_cfg.intelligence.custom_providers[0].base_url = "http://remote.example/v1".to_string();
    assert!(matches!(
        bad_url_cfg.validate(),
        Err(ConfigError::Validation {
            field: "intelligence.custom_providers",
            ..
        })
    ));

    let _ = std::fs::remove_dir_all(dir);
}
