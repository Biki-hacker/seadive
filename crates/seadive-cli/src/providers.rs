use std::collections::HashMap;
use std::io::Write;
use std::time::Duration;

use anyhow::Context;
use seadive_core::{AppConfig, default_config_path};
use seadive_intelligence::{IntelligenceError, ListedModel};
use seadive_runtime::CancelToken;
use seadive_session::{
    add_custom_provider_in_config, build_provider_summaries, credential_status, delete_credential,
    fetch_models_for_target, format_user_error, remove_custom_provider_in_config,
    resolve_credential_target_arg, resolve_models_target, store_credential,
    switch_provider_in_config,
};

use crate::commands::write_json;
use crate::{CredentialAction, ProviderAction};

pub(crate) fn run_credentials_command<W: Write>(
    config: &AppConfig,
    action: CredentialAction,
    out: &mut W,
) -> anyhow::Result<()> {
    match action {
        CredentialAction::Status { target, provider } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            let exists = credential_status(&name)?;
            writeln!(
                out,
                "credential `{name}`: {}",
                if exists { "present" } else { "missing" }
            )?;
        }
        CredentialAction::SetStdin { target, provider } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            let mut secret = String::new();
            std::io::stdin()
                .read_line(&mut secret)
                .context("failed to read secret from stdin")?;
            store_credential(&name, &secret)?;
            writeln!(
                out,
                "stored credential `{name}` in Windows Credential Manager"
            )?;
        }
        CredentialAction::Delete { target, provider } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            delete_credential(&name)?;
            writeln!(out, "deleted credential `{name}` (if present)")?;
        }
    }
    Ok(())
}

pub(crate) fn run_provider_command<W: Write>(
    mut config: AppConfig,
    config_path: Option<&std::path::Path>,
    env_keys: &HashMap<String, String>,
    action: ProviderAction,
    out: &mut W,
) -> anyhow::Result<()> {
    match action {
        ProviderAction::List { json } => {
            let summaries = build_provider_summaries(&config, env_keys);
            if json {
                return write_json(&summaries, out);
            }
            writeln!(out, "Configured Intelligence Providers (Top 10 + Custom):")?;
            for s in &summaries {
                let mark = if s.active { "*" } else { " " };
                let auth = if s.credential_present {
                    "Key OK"
                } else if s.auth_optional {
                    "Local/Optional"
                } else {
                    "No Key"
                };
                writeln!(
                    out,
                    "{mark} {:<12} | {:<18} | {:<14} | {}",
                    s.id, s.name, auth, s.base_url
                )?;
            }
            Ok(())
        }
        ProviderAction::Models {
            provider,
            base_url,
            json,
        } => {
            let target = resolve_models_target(&config, provider.as_deref(), base_url.as_deref())?;
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("failed to build async runtime")?;
            let timeout = Duration::from_millis(config.intelligence.timeout_ms.max(5_000));
            let models: Vec<ListedModel> = match rt.block_on(fetch_models_for_target(
                &target,
                env_keys,
                timeout,
                &CancelToken::new(),
            )) {
                Ok((list, _)) => list,
                Err(
                    err @ (IntelligenceError::AuthenticationFailed { .. }
                    | IntelligenceError::HttpStatus { status: 404, .. }),
                ) if !target.auth_optional => {
                    let env_hint = if target.env_vars.is_empty() {
                        "SEADIVE_API_KEY".to_string()
                    } else {
                        target.env_vars.join(" / ")
                    };
                    let cred_hint = target
                        .credential_target
                        .as_deref()
                        .map_or_else(String::new, |t| {
                            format!(" or run `seadive credentials set-stdin --target {t}`")
                        });
                    anyhow::bail!(
                        "{} requires an API key to list models ({err}). Set {env_hint}{cred_hint}.",
                        target.label
                    );
                }
                Err(err) => return Err(anyhow::anyhow!("{}", format_user_error(&err.to_string()))),
            };

            if json {
                return write_json(&models, out);
            }
            writeln!(
                out,
                "Compatible models for {} ({}) [{} found]:",
                target.label,
                target.base_url,
                models.len()
            )?;
            for m in &models {
                let mut tags = Vec::new();
                if m.supports_vision == Some(true) {
                    tags.push("vision".to_string());
                }
                if let Some(ctx) = m.context_length {
                    tags.push(format!("{}k ctx", ctx / 1000));
                }
                let suffix = if tags.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", tags.join(", "))
                };
                if let Some(dn) = &m.display_name {
                    writeln!(out, "  - {} ({dn}){suffix}", m.id)?;
                } else {
                    writeln!(out, "  - {}{suffix}", m.id)?;
                }
            }
            Ok(())
        }
        ProviderAction::Use { provider, model } => {
            let save_path = config_path
                .map(std::path::Path::to_path_buf)
                .or_else(default_config_path)
                .context("cannot determine config.toml path to save provider selection")?;
            let display_name = switch_provider_in_config(
                &mut config,
                &provider,
                model.as_deref(),
                Some(&save_path),
            )?;
            writeln!(
                out,
                "Active provider set to {display_name} ({}) -> {} [saved to {}]",
                config.intelligence.model,
                config.intelligence.base_url,
                save_path.display()
            )?;
            Ok(())
        }
        ProviderAction::Add {
            name,
            base_url,
            model,
            api_key_stdin,
            no_auth,
            r#use,
        } => {
            let save_path = config_path
                .map(std::path::Path::to_path_buf)
                .or_else(default_config_path)
                .context("cannot determine config.toml path to save custom provider")?;
            let secret_opt = if api_key_stdin {
                let mut secret = String::new();
                std::io::stdin()
                    .read_line(&mut secret)
                    .context("failed to read API key from stdin")?;
                let trimmed = secret.trim().to_string();
                if trimmed.is_empty() {
                    anyhow::bail!("API key read from stdin must not be empty");
                }
                Some(trimmed)
            } else {
                None
            };
            let profile = add_custom_provider_in_config(
                &mut config,
                &name,
                &base_url,
                model.as_deref(),
                secret_opt.as_deref(),
                no_auth,
                r#use,
                Some(&save_path),
            )?;
            writeln!(
                out,
                "Saved custom provider `{}` ({}, auth_optional={}, credential_target=`{}`){}",
                profile.name,
                profile.base_url,
                profile.auth_optional,
                profile.credential_target,
                if r#use { " and set as active" } else { "" }
            )?;
            Ok(())
        }
        ProviderAction::Remove { name } => {
            let save_path = config_path
                .map(std::path::Path::to_path_buf)
                .or_else(default_config_path)
                .context("cannot determine config.toml path")?;
            let (removed, was_active) =
                remove_custom_provider_in_config(&mut config, &name, Some(&save_path))?;
            if was_active {
                writeln!(
                    out,
                    "Removed active custom provider `{}`; reverted to default provider ({})",
                    removed.name, config.intelligence.model
                )?;
            } else {
                writeln!(out, "Removed custom provider `{}`", removed.name)?;
            }
            Ok(())
        }
    }
}
