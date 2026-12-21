use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;
use seadive_core::{
    AppConfig, CustomProviderProfile, IntelligenceConfig, ProviderKind, is_loopback_provider_url,
    save_config,
};
use seadive_intelligence::{
    CredentialSource, IntelligenceError, ListedModel, POPULAR_PROVIDERS, custom_credential_target,
    fetch_compatible_models, find_provider_preset, preset_for_base_url,
};
use seadive_runtime::CancelToken;
use serde::{Deserialize, Serialize};

use crate::key_store::{
    ProviderKeyMeta, add_provider_key, bucket_key, clear_provider_keys, list_all_provider_keys,
    list_enabled_api_keys, resolve_keys_path,
};

/// Summary row for a built-in or saved custom provider (`seadive provider list`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSummary {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub default_model: Option<String>,
    pub credential_target: String,
    pub auth_optional: bool,
    pub auth_env_vars: Vec<String>,
    pub credential_present: bool,
    #[serde(default)]
    pub enabled_key_count: usize,
    #[serde(default)]
    pub keys: Vec<ProviderKeyMeta>,
    pub active: bool,
    pub notes: String,
}

/// Target endpoint metadata used for fetching models, storing API keys, and switching providers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderTarget {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub credential_target: String,
    pub auth_optional: bool,
}

/// Resolved endpoint metadata for listing compatible `/models`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelsTarget {
    pub label: String,
    pub base_url: String,
    pub preset_id: Option<String>,
    pub credential_target: Option<String>,
    pub auth_optional: bool,
    pub env_vars: Vec<String>,
}

const KNOWN_API_KEY_ENV_VARS: &[&str] = &[];

/// Retained as a no-op so API keys are strictly sandboxed to `keys.dpapi` and never read from
/// device or user environment variables.
pub fn collect_provider_env_keys<F>(_env_lookup: &F) -> HashMap<String, String>
where
    F: Fn(&str) -> Option<String>,
{
    let _ = KNOWN_API_KEY_ENV_VARS;
    HashMap::new()
}

/// Always returns `None`: API keys are strictly sandboxed to `keys.dpapi` (never read from env).
#[must_use]
pub fn resolve_env_key_for_provider(
    _env_keys: &HashMap<String, String>,
    _base_url: &str,
    _preset_id: Option<&str>,
    _credential_target: &str,
) -> Option<String> {
    None
}

/// Resolves ordered enabled API keys strictly from the shared DPAPI `keys.dpapi` store.
/// Never reads Windows Credential Manager or device/user environment variables.
#[must_use]
pub fn resolve_keys_for_provider_at(
    keys_path: Option<&Path>,
    _env_keys: &HashMap<String, String>,
    _base_url: &str,
    _preset_id: Option<&str>,
    credential_target: &str,
) -> Vec<String> {
    if !credential_target.is_empty()
        && let Some(path) = keys_path
        && let Ok(keys) = list_enabled_api_keys(path, credential_target)
        && !keys.is_empty()
    {
        return keys;
    }
    Vec::new()
}

/// Resolves the highest-priority enabled API key strictly from the default DPAPI `keys.dpapi` store.
/// Never reads Windows Credential Manager or device/user environment variables.
#[must_use]
pub fn resolve_key_for_provider(
    env_keys: &HashMap<String, String>,
    base_url: &str,
    preset_id: Option<&str>,
    credential_target: &str,
) -> Option<String> {
    let default_path = resolve_keys_path(None);
    resolve_keys_for_provider_at(
        default_path.as_deref(),
        env_keys,
        base_url,
        preset_id,
        credential_target,
    )
    .into_iter()
    .next()
}

/// Resolves the human-readable name for the currently active intelligence provider.
#[must_use]
pub fn active_provider_display_name(intel: &IntelligenceConfig) -> String {
    if let Some(p) = &intel.preset {
        if let Some(builtin) = find_provider_preset(p) {
            return builtin.name.to_string();
        }
        if let Some(custom) = intel
            .custom_providers
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(p))
        {
            return custom.name.clone();
        }
    }
    if let Some(custom) = intel.custom_providers.iter().find(|c| {
        c.base_url
            .trim_end_matches('/')
            .eq_ignore_ascii_case(intel.base_url.trim_end_matches('/'))
    }) {
        return custom.name.clone();
    }
    if let Some(builtin) = preset_for_base_url(&intel.base_url) {
        return builtin.name.to_string();
    }
    intel.provider.to_string()
}

/// Builds the combined list of Top 10 built-in providers and any saved custom providers
/// backed by the shared DPAPI `keys.dpapi` file next to `config_path`.
#[must_use]
pub fn build_provider_summaries_at(
    config: &AppConfig,
    _env_keys: &HashMap<String, String>,
    config_path: Option<&Path>,
) -> Vec<ProviderSummary> {
    let keys_path = resolve_keys_path(config_path);
    let intel = &config.intelligence;
    let active_url_norm = intel
        .base_url
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let matched_custom = intel.custom_providers.iter().find(|c| {
        intel
            .preset
            .as_deref()
            .is_some_and(|p| c.name.eq_ignore_ascii_case(p))
            || c.base_url.trim().trim_end_matches('/').to_ascii_lowercase() == active_url_norm
    });
    let matched_preset = if matched_custom.is_some() {
        None
    } else {
        intel
            .preset
            .as_deref()
            .and_then(find_provider_preset)
            .or_else(|| preset_for_base_url(&intel.base_url))
    };

    // Decrypt and parse `keys.dpapi` once instead of once per provider row.
    let mut all_keys = keys_path
        .as_deref()
        .and_then(|kp| list_all_provider_keys(kp).ok())
        .unwrap_or_default();

    let mut out = Vec::with_capacity(POPULAR_PROVIDERS.len() + intel.custom_providers.len());
    for p in POPULAR_PROVIDERS {
        let keys = all_keys
            .remove(&bucket_key(p.credential_target))
            .unwrap_or_default();
        let enabled_key_count = keys.iter().filter(|k| k.enabled).count();
        let cred_present = enabled_key_count > 0;
        out.push(ProviderSummary {
            id: p.id.to_string(),
            name: p.name.to_string(),
            kind: "builtin".to_string(),
            base_url: p.base_url.to_string(),
            default_model: Some(p.default_model.to_string()),
            credential_target: p.credential_target.to_string(),
            auth_optional: p.auth_optional,
            auth_env_vars: Vec::new(),
            credential_present: cred_present,
            enabled_key_count,
            keys,
            active: matched_preset.is_some_and(|m| m.id == p.id),
            notes: p.notes.to_string(),
        });
    }
    for c in &intel.custom_providers {
        let keys = all_keys
            .remove(&bucket_key(&c.credential_target))
            .unwrap_or_default();
        let enabled_key_count = keys.iter().filter(|k| k.enabled).count();
        let cred_present = enabled_key_count > 0;
        out.push(ProviderSummary {
            id: c.name.clone(),
            name: c.name.clone(),
            kind: "custom".to_string(),
            base_url: c.base_url.clone(),
            default_model: c.default_model.clone(),
            credential_target: c.credential_target.clone(),
            auth_optional: c.auth_optional || is_loopback_provider_url(&c.base_url),
            auth_env_vars: Vec::new(),
            credential_present: cred_present,
            enabled_key_count,
            keys,
            active: matched_custom.is_some_and(|m| m.name.eq_ignore_ascii_case(&c.name)),
            notes: "User-saved custom OpenAI-compatible endpoint".to_string(),
        });
    }
    out
}

/// Builds the combined list of Top 10 built-in providers and any saved custom providers.
#[must_use]
pub fn build_provider_summaries(
    config: &AppConfig,
    env_keys: &HashMap<String, String>,
) -> Vec<ProviderSummary> {
    build_provider_summaries_at(config, env_keys, None)
}

/// Shared [`CredentialSource`] resolving ordered enabled keys strictly from `keys.dpapi`
/// (never Windows Credential Manager and never device/user environment variables).
pub struct EnvCredResolver {
    env_keys: HashMap<String, String>,
    base_url: String,
    preset: Option<String>,
    keys_path: Option<PathBuf>,
}

impl EnvCredResolver {
    #[must_use]
    pub fn new(intel: &IntelligenceConfig, env_keys: HashMap<String, String>) -> Self {
        Self::new_with_config_path(intel, env_keys, None)
    }

    #[must_use]
    pub fn new_with_config_path(
        intel: &IntelligenceConfig,
        env_keys: HashMap<String, String>,
        config_path: Option<&Path>,
    ) -> Self {
        Self {
            env_keys,
            base_url: intel.base_url.clone(),
            preset: intel.preset.clone(),
            keys_path: resolve_keys_path(config_path),
        }
    }
}

impl CredentialSource for EnvCredResolver {
    fn resolve_api_keys(&self, target: &str) -> Result<Vec<String>, IntelligenceError> {
        let keys = resolve_keys_for_provider_at(
            self.keys_path.as_deref(),
            &self.env_keys,
            &self.base_url,
            self.preset.as_deref(),
            target,
        );
        if !keys.is_empty() {
            return Ok(keys);
        }
        Err(IntelligenceError::ProviderUnavailable {
            detail: format!(
                "no enabled API keys configured for `{target}`; enter one in GUI Providers, TUI [F9], or via `seadive credentials add-stdin`"
            ),
        })
    }

    fn resolve_api_key(&self, target: &str) -> Result<String, IntelligenceError> {
        self.resolve_api_keys(target)?
            .into_iter()
            .next()
            .ok_or_else(|| IntelligenceError::ProviderUnavailable {
                detail: format!("no enabled API keys configured for `{target}`"),
            })
    }

    fn resolve_optional_api_keys(&self, target: &str) -> Result<Vec<String>, IntelligenceError> {
        Ok(resolve_keys_for_provider_at(
            self.keys_path.as_deref(),
            &self.env_keys,
            &self.base_url,
            self.preset.as_deref(),
            target,
        ))
    }
}

/// Resolves the encrypted `keys.dpapi` bucket target for a provider name or explicit target override.
pub fn resolve_credential_target_arg(
    config: &AppConfig,
    provider: Option<&str>,
    target: Option<&str>,
) -> anyhow::Result<String> {
    if let Some(t) = target {
        return Ok(t.to_string());
    }
    if let Some(p) = provider {
        if let Some(builtin) = find_provider_preset(p) {
            return Ok(builtin.credential_target.to_string());
        }
        if let Some(custom) = config
            .intelligence
            .custom_providers
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(p.trim()))
        {
            return Ok(custom.credential_target.clone());
        }
        anyhow::bail!(
            "unknown provider `{p}`; run `seadive provider list` to see built-in and saved custom providers"
        );
    }
    Ok(config.intelligence.credential_target.clone())
}

/// Returns `true` when at least one enabled key exists in `keys.dpapi` for `target`.
pub fn credential_status_at(config_path: Option<&Path>, target: &str) -> anyhow::Result<bool> {
    let path = resolve_keys_path(config_path)
        .context("cannot determine encrypted key store path (keys.dpapi)")?;
    Ok(!list_enabled_api_keys(&path, target)?.is_empty())
}

/// Returns `true` when at least one enabled key exists in the default `keys.dpapi` for `target`.
pub fn credential_status(target: &str) -> anyhow::Result<bool> {
    credential_status_at(None, target)
}

/// Stores a new enabled API key in the DPAPI `keys.dpapi` store beside `config_path`.
pub fn store_credential_at(
    config_path: Option<&Path>,
    target: &str,
    secret: &str,
) -> anyhow::Result<()> {
    let path = resolve_keys_path(config_path)
        .context("cannot determine encrypted key store path (keys.dpapi)")?;
    add_provider_key(&path, target, None, secret)?;
    Ok(())
}

/// Stores a new enabled API key in the default DPAPI `keys.dpapi` store.
pub fn store_credential(target: &str, secret: &str) -> anyhow::Result<()> {
    store_credential_at(None, target, secret)
}

/// Clears all stored keys for `target` from `keys.dpapi` beside `config_path`.
pub fn delete_credential_at(config_path: Option<&Path>, target: &str) -> anyhow::Result<()> {
    let path = resolve_keys_path(config_path)
        .context("cannot determine encrypted key store path (keys.dpapi)")?;
    clear_provider_keys(&path, target)?;
    Ok(())
}

/// Clears all stored keys for `target` from the default `keys.dpapi`.
pub fn delete_credential(target: &str) -> anyhow::Result<()> {
    delete_credential_at(None, target)
}

/// Resolves target endpoint metadata for `/models` discovery without leaking the active provider's
/// stored credential to an unrelated ad-hoc `--base-url`.
pub fn resolve_models_target(
    config: &AppConfig,
    provider: Option<&str>,
    base_url: Option<&str>,
) -> anyhow::Result<ModelsTarget> {
    if let Some(url) = base_url {
        let trimmed_url = url.trim().to_string();
        let matched = preset_for_base_url(&trimmed_url);
        let loopback = is_loopback_provider_url(&trimmed_url);
        return Ok(ModelsTarget {
            label: matched.map_or_else(|| trimmed_url.clone(), |p| p.name.to_string()),
            base_url: trimmed_url,
            preset_id: matched.map(|p| p.id.to_string()),
            // Never fall back to `config.intelligence.credential_target` on an unrelated ad-hoc URL.
            credential_target: matched.map(|p| p.credential_target.to_string()),
            auth_optional: loopback || matched.is_some_and(|p| p.auth_optional),
            env_vars: Vec::new(),
        });
    }
    if let Some(q) = provider {
        if let Some(p) = find_provider_preset(q) {
            return Ok(ModelsTarget {
                label: p.name.to_string(),
                base_url: p.base_url.to_string(),
                preset_id: Some(p.id.to_string()),
                credential_target: Some(p.credential_target.to_string()),
                auth_optional: p.auth_optional,
                env_vars: Vec::new(),
            });
        }
        if let Some(c) = config
            .intelligence
            .custom_providers
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(q.trim()))
        {
            return Ok(ModelsTarget {
                label: c.name.clone(),
                base_url: c.base_url.clone(),
                preset_id: Some(c.name.clone()),
                credential_target: Some(c.credential_target.clone()),
                auth_optional: c.auth_optional || is_loopback_provider_url(&c.base_url),
                env_vars: Vec::new(),
            });
        }
        anyhow::bail!(
            "unknown provider `{q}`; run `seadive provider list` to see available providers"
        );
    }
    Ok(ModelsTarget {
        label: active_provider_display_name(&config.intelligence),
        base_url: config.intelligence.base_url.clone(),
        preset_id: config.intelligence.preset.clone(),
        credential_target: Some(config.intelligence.credential_target.clone()),
        auth_optional: config.intelligence.auth_optional
            || is_loopback_provider_url(&config.intelligence.base_url),
        env_vars: Vec::new(),
    })
}

/// Fetches compatible models from `target`, failing over across enabled keys in priority order.
pub async fn fetch_models_for_target_at(
    target: &ModelsTarget,
    env_keys: &HashMap<String, String>,
    config_path: Option<&Path>,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(Vec<ListedModel>, bool), IntelligenceError> {
    let cred_ref = target.credential_target.as_deref().unwrap_or("");
    let keys_path = resolve_keys_path(config_path);
    let keys = resolve_keys_for_provider_at(
        keys_path.as_deref(),
        env_keys,
        &target.base_url,
        target.preset_id.as_deref(),
        cred_ref,
    );
    if keys.is_empty() {
        let list = fetch_compatible_models(&target.base_url, None, timeout, cancel).await?;
        return Ok((list, false));
    }
    let mut last_err = None;
    for key in &keys {
        match fetch_compatible_models(&target.base_url, Some(key), timeout, cancel).await {
            Ok(list) => return Ok((list, true)),
            Err(
                err @ (IntelligenceError::AuthenticationFailed { .. }
                | IntelligenceError::RateLimited { .. }
                | IntelligenceError::HttpStatus {
                    status: 401 | 402 | 403 | 429 | 500 | 502 | 503 | 504,
                    ..
                }),
            ) => {
                last_err = Some(err);
            }
            Err(err) => return Err(err),
        }
    }
    Err(
        last_err.unwrap_or_else(|| IntelligenceError::AuthenticationFailed {
            detail: "all enabled API keys failed".to_string(),
        }),
    )
}

/// Fetches compatible models from `target` with cancellation support using default `keys.dpapi`.
pub async fn fetch_models_for_target(
    target: &ModelsTarget,
    env_keys: &HashMap<String, String>,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(Vec<ListedModel>, bool), IntelligenceError> {
    fetch_models_for_target_at(target, env_keys, None, timeout, cancel).await
}

/// Switches active provider and model in `config` cleanly, rejecting blank models and never
/// keeping a stale model from an unrelated provider when a custom profile has no default.
pub fn switch_provider_in_config(
    config: &mut AppConfig,
    provider: &str,
    model: Option<&str>,
    save_path: Option<&Path>,
) -> anyhow::Result<String> {
    let clean_model = match model {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                anyhow::bail!("model ID must not be empty");
            }
            Some(trimmed.to_string())
        }
        None => None,
    };

    let mut candidate = config.clone();
    let display_name = if let Some(preset) = find_provider_preset(provider) {
        candidate.intelligence.provider = ProviderKind::OpenAi;
        candidate.intelligence.preset = Some(preset.id.to_string());
        candidate.intelligence.base_url = preset.base_url.to_string();
        candidate.intelligence.credential_target = preset.credential_target.to_string();
        candidate.intelligence.auth_optional = preset.auth_optional;
        candidate.intelligence.model =
            clean_model.unwrap_or_else(|| preset.default_model.to_string());
        preset.name.to_string()
    } else if let Some(custom) = candidate
        .intelligence
        .custom_providers
        .iter_mut()
        .find(|c| c.name.eq_ignore_ascii_case(provider.trim()))
    {
        let resolved_model = match clean_model {
            Some(m) => {
                custom.default_model = Some(m.clone());
                m
            }
            None => match custom.default_model.as_deref().map(str::trim) {
                Some(dm) if !dm.is_empty() => dm.to_string(),
                _ => anyhow::bail!(
                    "custom provider `{}` has no default model; specify one with --model or pick one in Providers",
                    custom.name
                ),
            },
        };
        candidate.intelligence.provider = ProviderKind::OpenAi;
        candidate.intelligence.preset = Some(custom.name.clone());
        candidate.intelligence.base_url = custom.base_url.clone();
        candidate.intelligence.credential_target = custom.credential_target.clone();
        candidate.intelligence.auth_optional =
            custom.auth_optional || is_loopback_provider_url(&custom.base_url);
        candidate.intelligence.model = resolved_model;
        custom.name.clone()
    } else {
        anyhow::bail!(
            "unknown provider `{provider}`; run `seadive provider list` to see Top 10 presets and saved custom providers"
        );
    };

    candidate.validate().context("invalid provider settings")?;
    if let Some(path) = save_path {
        save_config(path, &candidate).context("failed to save config.toml")?;
    }
    *config = candidate;
    Ok(display_name)
}

/// Atomically validates, optionally stores credential in `keys.dpapi`, and persists a custom provider.
#[allow(clippy::too_many_arguments)]
pub fn add_custom_provider_in_config_at(
    config: &mut AppConfig,
    name: &str,
    base_url: &str,
    model: Option<&str>,
    api_key: Option<&str>,
    no_auth: bool,
    activate: bool,
    save_path: Option<&Path>,
) -> anyhow::Result<CustomProviderProfile> {
    let trimmed_name = name.trim();
    if trimmed_name.is_empty() {
        anyhow::bail!("custom provider name must not be empty");
    }
    if find_provider_preset(trimmed_name).is_some() {
        anyhow::bail!(
            "`{trimmed_name}` matches a built-in provider preset; choose a distinct custom name"
        );
    }
    if config
        .intelligence
        .custom_providers
        .iter()
        .any(|c| c.name.eq_ignore_ascii_case(trimmed_name))
    {
        anyhow::bail!("custom provider `{trimmed_name}` already exists; remove it first");
    }
    let target = custom_credential_target(trimmed_name);
    if let Some(colliding) = config
        .intelligence
        .custom_providers
        .iter()
        .find(|c| c.credential_target.eq_ignore_ascii_case(&target))
    {
        anyhow::bail!(
            "custom provider `{trimmed_name}` collides on credential target `{target}` with `{}`; pick a more distinct name",
            colliding.name
        );
    }

    let clean_url = base_url.trim().trim_end_matches('/').to_string();
    let trimmed_key = api_key.map(str::trim).filter(|s| !s.is_empty());
    let auth_optional = no_auth || (trimmed_key.is_none() && is_loopback_provider_url(&clean_url));
    let clean_model = model
        .map(|m| m.trim().to_string())
        .filter(|m| !m.is_empty());

    let profile = CustomProviderProfile {
        name: trimmed_name.to_string(),
        base_url: clean_url.clone(),
        credential_target: target.clone(),
        auth_optional,
        default_model: clean_model.clone(),
    };

    let mut candidate = config.clone();
    candidate
        .intelligence
        .custom_providers
        .push(profile.clone());
    if activate {
        candidate.intelligence.provider = ProviderKind::OpenAi;
        candidate.intelligence.preset = Some(trimmed_name.to_string());
        candidate.intelligence.base_url = clean_url;
        candidate.intelligence.credential_target = target.clone();
        candidate.intelligence.auth_optional = auth_optional;
        if let Some(m) = clean_model {
            candidate.intelligence.model = m;
        }
    }

    // Validate BEFORE writing secrets to keys.dpapi so rejected configs leave no orphan keys.
    candidate
        .validate()
        .context("invalid custom provider configuration")?;

    let mut stored_key = false;
    if let Some(secret) = trimmed_key {
        store_credential_at(save_path, &target, secret)?;
        stored_key = true;
    }

    if let Some(path) = save_path
        && let Err(err) = save_config(path, &candidate)
    {
        if stored_key {
            let _ = delete_credential_at(save_path, &target);
        }
        return Err(err).context("failed to save custom provider to config.toml");
    }

    *config = candidate;
    Ok(profile)
}

/// Atomically validates, optionally stores credential, and persists a new custom provider.
#[allow(clippy::too_many_arguments)]
pub fn add_custom_provider_in_config(
    config: &mut AppConfig,
    name: &str,
    base_url: &str,
    model: Option<&str>,
    api_key: Option<&str>,
    no_auth: bool,
    activate: bool,
    save_path: Option<&Path>,
) -> anyhow::Result<CustomProviderProfile> {
    add_custom_provider_in_config_at(
        config, name, base_url, model, api_key, no_auth, activate, save_path,
    )
}

/// Removes a custom provider, deletes its keys from `keys.dpapi`, resets dangling active config cleanly,
/// and saves `config.toml` if `save_path` is provided.
pub fn remove_custom_provider_in_config_at(
    config: &mut AppConfig,
    name: &str,
    save_path: Option<&Path>,
) -> anyhow::Result<(CustomProviderProfile, bool)> {
    let trimmed = name.trim();
    let Some(pos) = config
        .intelligence
        .custom_providers
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(trimmed))
    else {
        anyhow::bail!("custom provider `{trimmed}` not found");
    };

    let mut candidate = config.clone();
    let removed = candidate.intelligence.custom_providers.remove(pos);
    let was_active = candidate
        .intelligence
        .preset
        .as_deref()
        .is_some_and(|p| p.eq_ignore_ascii_case(&removed.name))
        || candidate
            .intelligence
            .credential_target
            .eq_ignore_ascii_case(&removed.credential_target);

    if was_active {
        let default_intel = IntelligenceConfig::default();
        candidate.intelligence.provider = default_intel.provider;
        candidate.intelligence.preset = default_intel.preset;
        candidate.intelligence.base_url = default_intel.base_url;
        candidate.intelligence.model = default_intel.model;
        candidate.intelligence.credential_target = default_intel.credential_target;
        candidate.intelligence.auth_optional = default_intel.auth_optional;
    }

    if let Some(path) = save_path {
        save_config(path, &candidate).context("failed to update config.toml")?;
    }
    if let Err(err) = delete_credential_at(save_path, &removed.credential_target) {
        tracing::warn!(target = %removed.credential_target, %err, "failed deleting custom provider keys");
    }
    *config = candidate;
    Ok((removed, was_active))
}

/// Removes a custom provider, deletes its keys, resets dangling active config cleanly,
/// and saves `config.toml` if `save_path` is provided.
pub fn remove_custom_provider_in_config(
    config: &mut AppConfig,
    name: &str,
    save_path: Option<&Path>,
) -> anyhow::Result<(CustomProviderProfile, bool)> {
    remove_custom_provider_in_config_at(config, name, save_path)
}

/// Case-insensitive ASCII substring search without allocations.
#[must_use]
pub fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(nb.len())
        .any(|w| w.eq_ignore_ascii_case(nb))
}

/// Filters a list of discovered models by case-insensitive substring on `id` or `display_name`.
#[must_use]
pub fn filter_listed_models<'a>(models: &'a [ListedModel], filter: &str) -> Vec<&'a ListedModel> {
    let q = filter.trim();
    if q.is_empty() {
        return models.iter().collect();
    }
    models
        .iter()
        .filter(|m| {
            contains_ascii_ignore_case(&m.id, q)
                || m.display_name
                    .as_deref()
                    .is_some_and(|n| contains_ascii_ignore_case(n, q))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_vars_never_supply_api_keys_or_key_ok_status() -> Result<(), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("seadive-sandbox-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let cfg_path = dir.join("config.toml");
        let keys_path = resolve_keys_path(Some(&cfg_path)).ok_or("missing keys path")?;
        let env_keys = HashMap::from([
            ("SEADIVE_API_KEY".to_string(), "sk-env-seadive".to_string()),
            ("OPENAI_API_KEY".to_string(), "sk-env-openai".to_string()),
            ("GEMINI_API_KEY".to_string(), "sk-env-gemini".to_string()),
        ]);

        let resolved = resolve_keys_for_provider_at(
            Some(&keys_path),
            &env_keys,
            "https://api.openai.com/v1",
            Some("openai"),
            "Seadive/OpenAI/api_key",
        );
        assert!(
            resolved.is_empty(),
            "env vars must never resolve as API keys: {resolved:?}"
        );

        let cfg = AppConfig::default();
        let summaries = build_provider_summaries_at(&cfg, &env_keys, Some(&cfg_path));
        assert!(
            summaries.iter().all(|s| !s.credential_present),
            "env vars must never mark providers Key OK"
        );

        let resolver =
            EnvCredResolver::new_with_config_path(&cfg.intelligence, env_keys, Some(&cfg_path));
        assert!(
            resolver
                .resolve_api_keys(&cfg.intelligence.credential_target)
                .is_err()
        );
        assert!(
            resolver
                .resolve_optional_api_keys(&cfg.intelligence.credential_target)?
                .is_empty()
        );

        // Once entered into keys.dpapi, it resolves strictly from keys.dpapi.
        store_credential_at(Some(&cfg_path), "Seadive/OpenAI/api_key", "sk-user-entered")?;
        let after = build_provider_summaries_at(&cfg, &HashMap::new(), Some(&cfg_path));
        assert!(
            after
                .iter()
                .any(|s| s.id == "openai" && s.credential_present && s.enabled_key_count == 1)
        );

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
