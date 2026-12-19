use std::collections::HashMap;
use std::path::Path;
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
use seadive_windows::credentials;
use serde::{Deserialize, Serialize};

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

const KNOWN_API_KEY_ENV_VARS: &[&str] = &[
    "SEADIVE_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "ANTHROPIC_API_KEY",
    "OPENROUTER_API_KEY",
    "GROQ_API_KEY",
    "DEEPSEEK_API_KEY",
    "MISTRAL_API_KEY",
    "XAI_API_KEY",
    "TOGETHER_API_KEY",
    "OLLAMA_API_KEY",
];

/// Collects non-blank provider API key environment variables via `env_lookup`.
pub fn collect_provider_env_keys<F>(env_lookup: &F) -> HashMap<String, String>
where
    F: Fn(&str) -> Option<String>,
{
    let mut map = HashMap::new();
    for &name in KNOWN_API_KEY_ENV_VARS {
        if let Some(val) = env_lookup(name)
            && !val.trim().is_empty()
        {
            map.insert(name.to_string(), val);
        }
    }
    map
}

/// Resolves an API key from environment overrides strictly scoped to the target provider.
#[must_use]
pub fn resolve_env_key_for_provider(
    env_keys: &HashMap<String, String>,
    base_url: &str,
    preset_id: Option<&str>,
    credential_target: &str,
) -> Option<String> {
    if let Some(v) = env_keys.get("SEADIVE_API_KEY")
        && !v.trim().is_empty()
    {
        return Some(v.clone());
    }
    let matched_preset =
        preset_for_base_url(base_url).or_else(|| preset_id.and_then(find_provider_preset));
    if let Some(preset) = matched_preset {
        for &var_name in preset.auth_env_vars {
            if let Some(v) = env_keys.get(var_name)
                && !v.trim().is_empty()
            {
                return Some(v.clone());
            }
        }
    }
    if credential_target == "Seadive/OpenAI/api_key"
        && let Some(v) = env_keys.get("OPENAI_API_KEY")
        && !v.trim().is_empty()
    {
        return Some(v.clone());
    }
    None
}

/// Resolves a provider API key from scoped env vars first, then Windows Credential Manager.
/// Never leaks `OPENAI_API_KEY` to unrelated third-party or ad-hoc providers.
#[must_use]
pub fn resolve_key_for_provider(
    env_keys: &HashMap<String, String>,
    base_url: &str,
    preset_id: Option<&str>,
    credential_target: &str,
) -> Option<String> {
    if let Some(env_val) =
        resolve_env_key_for_provider(env_keys, base_url, preset_id, credential_target)
    {
        return Some(env_val);
    }
    if !credential_target.is_empty()
        && let Ok(Some(secret)) = credentials::read_secret(credential_target)
        && !secret.trim().is_empty()
    {
        return Some(secret);
    }
    None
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

/// Builds the combined list of Top 10 built-in providers and any saved custom providers.
#[must_use]
pub fn build_provider_summaries(
    config: &AppConfig,
    env_keys: &HashMap<String, String>,
) -> Vec<ProviderSummary> {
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

    let mut out = Vec::with_capacity(POPULAR_PROVIDERS.len() + intel.custom_providers.len());
    for p in POPULAR_PROVIDERS {
        let cred_present =
            resolve_key_for_provider(env_keys, p.base_url, Some(p.id), p.credential_target)
                .is_some();
        out.push(ProviderSummary {
            id: p.id.to_string(),
            name: p.name.to_string(),
            kind: "builtin".to_string(),
            base_url: p.base_url.to_string(),
            default_model: Some(p.default_model.to_string()),
            credential_target: p.credential_target.to_string(),
            auth_optional: p.auth_optional,
            auth_env_vars: p.auth_env_vars.iter().map(|s| (*s).to_string()).collect(),
            credential_present: cred_present,
            active: matched_preset.is_some_and(|m| m.id == p.id),
            notes: p.notes.to_string(),
        });
    }
    for c in &intel.custom_providers {
        let cred_present =
            resolve_key_for_provider(env_keys, &c.base_url, Some(&c.name), &c.credential_target)
                .is_some();
        out.push(ProviderSummary {
            id: c.name.clone(),
            name: c.name.clone(),
            kind: "custom".to_string(),
            base_url: c.base_url.clone(),
            default_model: c.default_model.clone(),
            credential_target: c.credential_target.clone(),
            auth_optional: c.auth_optional || is_loopback_provider_url(&c.base_url),
            auth_env_vars: vec!["SEADIVE_API_KEY".to_string()],
            credential_present: cred_present,
            active: matched_custom.is_some_and(|m| m.name.eq_ignore_ascii_case(&c.name)),
            notes: "User-saved custom OpenAI-compatible endpoint".to_string(),
        });
    }
    out
}

/// Shared [`CredentialSource`] resolving scoped env vars and Windows Credential Manager secrets.
pub struct EnvCredResolver {
    env_keys: HashMap<String, String>,
    base_url: String,
    preset: Option<String>,
}

impl EnvCredResolver {
    #[must_use]
    pub fn new(intel: &IntelligenceConfig, env_keys: HashMap<String, String>) -> Self {
        Self {
            env_keys,
            base_url: intel.base_url.clone(),
            preset: intel.preset.clone(),
        }
    }
}

impl CredentialSource for EnvCredResolver {
    fn resolve_api_key(&self, target: &str) -> Result<String, IntelligenceError> {
        if let Some(val) = resolve_env_key_for_provider(
            &self.env_keys,
            &self.base_url,
            self.preset.as_deref(),
            target,
        ) {
            return Ok(val);
        }
        match credentials::read_secret(target) {
            Ok(Some(secret)) if !secret.trim().is_empty() => Ok(secret),
            Ok(_) => {
                let env_hint = preset_for_base_url(&self.base_url)
                    .or_else(|| self.preset.as_deref().and_then(find_provider_preset))
                    .map_or_else(
                        || "SEADIVE_API_KEY".to_string(),
                        |p| p.auth_env_vars.join(" / "),
                    );
                Err(IntelligenceError::ProviderUnavailable {
                    detail: format!(
                        "no API key found in {env_hint} or Windows Credential Manager (`{target}`)"
                    ),
                })
            }
            Err(err) => Err(IntelligenceError::ProviderUnavailable {
                detail: err.to_string(),
            }),
        }
    }
}

/// Resolves the Windows Credential Manager target for a provider name or explicit target override.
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

/// Returns `true` when a non-blank secret exists in Windows Credential Manager for `target`.
pub fn credential_status(target: &str) -> anyhow::Result<bool> {
    Ok(credentials::read_secret(target)
        .context("failed to query Windows Credential Manager")?
        .is_some_and(|s| !s.trim().is_empty()))
}

/// Stores a non-blank secret in Windows Credential Manager under `target`.
pub fn store_credential(target: &str, secret: &str) -> anyhow::Result<()> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        anyhow::bail!("API key must not be empty");
    }
    credentials::store_secret(target, "seadive", trimmed)
        .context("failed to store credential in Windows Credential Manager")
}

/// Deletes a secret from Windows Credential Manager (no error if absent).
pub fn delete_credential(target: &str) -> anyhow::Result<()> {
    credentials::delete_secret(target)
        .context("failed to delete credential from Windows Credential Manager")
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
            env_vars: matched.map_or_else(
                || vec!["SEADIVE_API_KEY".to_string()],
                |p| p.auth_env_vars.iter().map(|s| (*s).to_string()).collect(),
            ),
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
                env_vars: p.auth_env_vars.iter().map(|s| (*s).to_string()).collect(),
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
                env_vars: vec!["SEADIVE_API_KEY".to_string()],
            });
        }
        anyhow::bail!(
            "unknown provider `{q}`; run `seadive provider list` to see available providers"
        );
    }
    let matched = preset_for_base_url(&config.intelligence.base_url);
    Ok(ModelsTarget {
        label: active_provider_display_name(&config.intelligence),
        base_url: config.intelligence.base_url.clone(),
        preset_id: config.intelligence.preset.clone(),
        credential_target: Some(config.intelligence.credential_target.clone()),
        auth_optional: config.intelligence.auth_optional
            || is_loopback_provider_url(&config.intelligence.base_url),
        env_vars: matched.map_or_else(
            || vec!["SEADIVE_API_KEY".to_string()],
            |p| p.auth_env_vars.iter().map(|s| (*s).to_string()).collect(),
        ),
    })
}

/// Fetches compatible models from `target` with cancellation support.
pub async fn fetch_models_for_target(
    target: &ModelsTarget,
    env_keys: &HashMap<String, String>,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<(Vec<ListedModel>, bool), IntelligenceError> {
    let cred_ref = target.credential_target.as_deref().unwrap_or("");
    let api_key = resolve_key_for_provider(
        env_keys,
        &target.base_url,
        target.preset_id.as_deref(),
        cred_ref,
    );
    let has_key = api_key.is_some();
    let list =
        fetch_compatible_models(&target.base_url, api_key.as_deref(), timeout, cancel).await?;
    Ok((list, has_key))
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

    // Validate BEFORE writing secrets to Windows Credential Manager so rejected configs leave no orphan keys.
    candidate
        .validate()
        .context("invalid custom provider configuration")?;

    let mut stored_key = false;
    if let Some(secret) = trimmed_key {
        store_credential(&target, secret)?;
        stored_key = true;
    }

    if let Some(path) = save_path
        && let Err(err) = save_config(path, &candidate)
    {
        if stored_key {
            let _ = credentials::delete_secret(&target);
        }
        return Err(err).context("failed to save custom provider to config.toml");
    }

    *config = candidate;
    Ok(profile)
}

/// Removes a custom provider, deletes its credential, resets dangling active config cleanly,
/// and saves `config.toml` if `save_path` is provided.
pub fn remove_custom_provider_in_config(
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
    if let Err(err) = credentials::delete_secret(&removed.credential_target) {
        tracing::warn!(target = %removed.credential_target, %err, "failed deleting custom provider credential");
    }
    *config = candidate;
    Ok((removed, was_active))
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
