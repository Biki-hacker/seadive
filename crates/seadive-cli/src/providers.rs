use std::collections::HashMap;
use std::io::{IsTerminal, Write};
use std::time::Duration;

use anyhow::Context;
use seadive_core::{AppConfig, default_config_path, is_loopback_provider_url};
use seadive_intelligence::{IntelligenceError, ListedModel};
use seadive_runtime::CancelToken;
use seadive_session::{
    add_custom_provider_in_config_at, add_provider_key, build_provider_summaries_at,
    credential_status_at, delete_credential_at, delete_provider_key, fetch_models_for_target_at,
    format_user_error, list_provider_keys, move_provider_key, remove_custom_provider_in_config_at,
    rename_provider_key, resolve_credential_target_arg, resolve_keys_path, resolve_models_target,
    set_provider_key_enabled, store_credential_at, switch_provider_in_config,
};

use crate::commands::write_json;
use crate::{CredentialAction, ProviderAction};

pub(crate) fn run_credentials_command<W: Write>(
    config: &AppConfig,
    config_path: Option<&std::path::Path>,
    action: CredentialAction,
    out: &mut W,
) -> anyhow::Result<()> {
    let keys_path = resolve_keys_path(config_path)
        .context("cannot determine shared encrypted key store path (keys.dpapi)")?;
    match action {
        CredentialAction::Status { target, provider } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            let exists = credential_status_at(config_path, &name)?;
            writeln!(
                out,
                "credential `{name}`: {}",
                if exists { "present" } else { "missing" }
            )?;
        }
        CredentialAction::List {
            target,
            provider,
            json,
        } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            let keys = list_provider_keys(&keys_path, &name)?;
            if json {
                return write_json(&keys, out);
            }
            if keys.is_empty() {
                writeln!(out, "No API keys saved for `{name}`.")?;
            } else {
                writeln!(out, "API keys for `{name}` (priority order):")?;
                for (idx, k) in keys.iter().enumerate() {
                    let st = if k.enabled { "ON " } else { "OFF" };
                    writeln!(
                        out,
                        "  #{} [id={}] [{st}] {:<18} {}",
                        idx + 1,
                        k.id,
                        k.name,
                        k.masked
                    )?;
                }
            }
        }
        CredentialAction::AddStdin {
            target,
            provider,
            name: label,
        }
        | CredentialAction::SetStdin {
            target,
            provider,
            name: label,
        } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            let mut secret = String::new();
            std::io::stdin()
                .read_line(&mut secret)
                .context("failed to read secret from stdin")?;
            let meta = add_provider_key(&keys_path, &name, label.as_deref(), &secret)?;
            writeln!(
                out,
                "saved key `{}` (id={}) for `{name}` in encrypted store {}",
                meta.name,
                meta.id,
                keys_path.display()
            )?;
        }
        CredentialAction::Rename {
            id,
            name: new_name,
            target,
            provider,
        } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            rename_provider_key(&keys_path, &name, id, &new_name)?;
            writeln!(out, "renamed key id={id} for `{name}` to `{new_name}`")?;
        }
        CredentialAction::Enable {
            id,
            target,
            provider,
        } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            set_provider_key_enabled(&keys_path, &name, id, true)?;
            writeln!(out, "enabled key id={id} for `{name}`")?;
        }
        CredentialAction::Disable {
            id,
            target,
            provider,
        } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            set_provider_key_enabled(&keys_path, &name, id, false)?;
            writeln!(out, "disabled key id={id} for `{name}`")?;
        }
        CredentialAction::Move {
            id,
            direction,
            target,
            provider,
        } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            let delta = match direction.trim().to_ascii_lowercase().as_str() {
                "up" => -1,
                "down" => 1,
                other => anyhow::bail!("expected --direction `up` or `down`, got `{other}`"),
            };
            move_provider_key(&keys_path, &name, id, delta)?;
            writeln!(out, "moved key id={id} {direction} for `{name}`")?;
        }
        CredentialAction::Delete {
            id,
            target,
            provider,
        } => {
            let name =
                resolve_credential_target_arg(config, provider.as_deref(), target.as_deref())?;
            if let Some(key_id) = id {
                delete_provider_key(&keys_path, &name, key_id)?;
                writeln!(out, "deleted key id={key_id} for `{name}`")?;
            } else {
                delete_credential_at(config_path, &name)?;
                writeln!(out, "deleted all keys for `{name}` (if present)")?;
            }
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
            let summaries = build_provider_summaries_at(&config, env_keys, config_path);
            if json {
                return write_json(&summaries, out);
            }
            writeln!(out, "Configured Intelligence Providers (Top 10 + Custom):")?;
            for s in &summaries {
                let mark = if s.active { "*" } else { " " };
                let auth = if !s.keys.is_empty() {
                    format!("{}/{} Keys", s.enabled_key_count, s.keys.len())
                } else if s.credential_present {
                    "Key OK".to_string()
                } else if s.auth_optional {
                    "Local/Optional".to_string()
                } else {
                    "No Key".to_string()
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
            let models: Vec<ListedModel> = match rt.block_on(fetch_models_for_target_at(
                &target,
                env_keys,
                config_path,
                timeout,
                &CancelToken::new(),
            )) {
                Ok((list, _)) => list,
                Err(
                    err @ (IntelligenceError::AuthenticationFailed { .. }
                    | IntelligenceError::HttpStatus { status: 404, .. }),
                ) if !target.auth_optional => {
                    let cred_hint = target
                        .credential_target
                        .as_deref()
                        .map_or_else(String::new, |t| {
                            format!(" Run `seadive credentials add-stdin --target {t}`.")
                        });
                    anyhow::bail!(
                        "{} requires an API key to list models ({err}).{cred_hint}",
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
            let profile = add_custom_provider_in_config_at(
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
                remove_custom_provider_in_config_at(&mut config, &name, Some(&save_path))?;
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

fn prompt_line<W: Write>(out: &mut W, label: &str) -> anyhow::Result<String> {
    write!(out, "{label}")?;
    out.flush()?;
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .context("failed reading input")?;
    Ok(line.trim().to_string())
}

/// Interactive first-run CLI setup wizard saving secrets exclusively to Windows Credential Manager.
pub(crate) fn run_setup_command<W: Write>(
    mut config: AppConfig,
    config_path: Option<&std::path::Path>,
    env_keys: &HashMap<String, String>,
    out: &mut W,
) -> anyhow::Result<()> {
    if !std::io::stdin().is_terminal() {
        anyhow::bail!(
            "`seadive setup` requires an interactive terminal. Configure non-interactively with `seadive provider use <id> --model <model>` and `seadive credentials set-stdin --provider <id>`."
        );
    }

    let save_path = config_path
        .map(std::path::Path::to_path_buf)
        .or_else(default_config_path)
        .context("cannot determine config.toml path")?;

    writeln!(
        out,
        "Seadive v{} — First-Run Setup",
        env!("CARGO_PKG_VERSION")
    )?;
    writeln!(
        out,
        "No API keys or personal data are bundled with Seadive. Keys are stored encrypted with Windows DPAPI in keys.dpapi beside config.toml (shared by GUI and CLI)."
    )?;
    writeln!(out)?;

    let summaries = build_provider_summaries_at(&config, env_keys, Some(&save_path));
    let builtins: Vec<_> = summaries.iter().filter(|s| s.kind == "builtin").collect();
    writeln!(out, "Select an AI provider:")?;
    for (idx, s) in builtins.iter().enumerate() {
        let status = if s.credential_present {
            "key OK"
        } else if s.auth_optional {
            "local/no key"
        } else {
            "needs key"
        };
        writeln!(
            out,
            "  {:>2}. {:<18} ({}) — {}",
            idx + 1,
            s.name,
            status,
            s.base_url
        )?;
    }
    let custom_choice = builtins.len() + 1;
    writeln!(
        out,
        "  {:>2}. Custom OpenAI-compatible endpoint (e.g. LM Studio, vLLM)",
        custom_choice
    )?;

    let raw_choice = prompt_line(out, &format!("Choice [1-{custom_choice}] (default 1): "))?;
    let choice: usize = if raw_choice.is_empty() {
        1
    } else {
        raw_choice
            .parse()
            .ok()
            .filter(|&n| (1..=custom_choice).contains(&n))
            .context("invalid provider selection")?
    };

    if choice == custom_choice {
        let name = prompt_line(out, "Custom provider name (e.g. LM Studio): ")?;
        if name.is_empty() {
            anyhow::bail!("provider name must not be empty");
        }
        let base_url = prompt_line(
            out,
            "Base URL (e.g. http://localhost:1234/v1 or https://api.example.com/v1): ",
        )?;
        let model = prompt_line(out, "Model ID: ")?;
        if model.is_empty() {
            anyhow::bail!("model ID must not be empty");
        }
        let key_prompt = if is_loopback_provider_url(&base_url) {
            "API Key (optional for localhost, press Enter to skip): "
        } else {
            "API Key (stored in Windows Credential Manager; blank skips): "
        };
        let key = prompt_line(out, key_prompt)?;
        let profile = add_custom_provider_in_config_at(
            &mut config,
            &name,
            &base_url,
            Some(&model),
            (!key.is_empty()).then_some(key.as_str()),
            false,
            true,
            Some(&save_path),
        )?;
        writeln!(
            out,
            "\nSaved and activated `{}` ({model}) -> {}\nConfig: {}",
            profile.name,
            profile.base_url,
            save_path.display()
        )?;
    } else {
        let chosen = builtins[choice - 1];
        let key_prompt = if chosen.credential_present {
            format!(
                "API Key for {} (already configured; press Enter to keep): ",
                chosen.name
            )
        } else if chosen.auth_optional {
            format!(
                "API Key for {} (optional for local endpoint; press Enter to skip): ",
                chosen.name
            )
        } else {
            format!(
                "API Key for {} (stored in Windows Credential Manager; Enter skips): ",
                chosen.name
            )
        };
        let key = prompt_line(out, &key_prompt)?;
        if !key.is_empty() {
            store_credential_at(Some(&save_path), &chosen.credential_target, &key)?;
            writeln!(
                out,
                "Stored API key in shared encrypted store (keys.dpapi) for `{}`.",
                chosen.credential_target
            )?;
        }
        let default_model = chosen.default_model.as_deref().unwrap_or("");
        let model_input = prompt_line(out, &format!("Model ID (default `{default_model}`): "))?;
        let model = if model_input.is_empty() {
            (!default_model.is_empty()).then_some(default_model)
        } else {
            Some(model_input.as_str())
        };
        let display = switch_provider_in_config(&mut config, &chosen.id, model, Some(&save_path))?;
        writeln!(
            out,
            "\nSaved and activated {display} ({}) -> {}\nConfig: {}",
            config.intelligence.model,
            config.intelligence.base_url,
            save_path.display()
        )?;
        if key.is_empty() && !chosen.credential_present && !chosen.auth_optional {
            writeln!(
                out,
                "Note: no API key was saved yet. Run `seadive credentials set-stdin --provider {}` or press [F9] in `seadive ui` before running tasks.",
                chosen.id
            )?;
        }
    }

    writeln!(
        out,
        "\nNext steps:\n  - Launch dashboard:   seadive ui\n  - Check environment:  seadive doctor\n  - Optional voice STT: seadive voice download (~192 MB CPU model)\n  - Optional icons:     seadive vision download (~3 MiB ONNX)\n  - Run a task:         seadive ask \"Open Notepad\""
    )?;
    Ok(())
}
