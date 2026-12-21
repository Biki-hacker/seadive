use std::collections::HashSet;
use std::sync::OnceLock;
use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, AUTHORIZATION};
use seadive_core::{extract_url_host, is_allowed_provider_url, parse_url_authority};
use seadive_runtime::CancelToken;
use serde::{Deserialize, Serialize};

use crate::error::IntelligenceError;

pub const ANTHROPIC_API_VERSION: &str = "2023-06-01";
const USER_AGENT: &str = concat!("seadive/", env!("CARGO_PKG_VERSION"));

/// Built-in preset metadata for a popular OpenAI-compatible intelligence provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub base_url: &'static str,
    pub default_model: &'static str,
    pub credential_target: &'static str,
    pub auth_env_vars: &'static [&'static str],
    pub auth_optional: bool,
    pub notes: &'static str,
}

/// Top 10 popular OpenAI-compatible providers curated for immediate model discovery and chat planning.
pub const POPULAR_PROVIDERS: [ProviderPreset; 10] = [
    ProviderPreset {
        id: "openai",
        name: "OpenAI",
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o",
        credential_target: "Seadive/OpenAI/api_key",
        auth_env_vars: &["OPENAI_API_KEY"],
        auth_optional: false,
        notes: "Flagship OpenAI GPT and reasoning models",
    },
    ProviderPreset {
        id: "google",
        name: "Google Gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-flash",
        credential_target: "Seadive/Google/api_key",
        auth_env_vars: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        auth_optional: false,
        notes: "Gemini API OpenAI compatibility layer",
    },
    ProviderPreset {
        id: "anthropic",
        name: "Anthropic Claude",
        base_url: "https://api.anthropic.com/v1",
        default_model: "claude-sonnet-5-5",
        credential_target: "Seadive/Anthropic/api_key",
        auth_env_vars: &["ANTHROPIC_API_KEY"],
        auth_optional: false,
        notes: "Claude API OpenAI compatibility layer",
    },
    ProviderPreset {
        id: "openrouter",
        name: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        default_model: "openai/gpt-4o-mini",
        credential_target: "Seadive/OpenRouter/api_key",
        auth_env_vars: &["OPENROUTER_API_KEY"],
        auth_optional: false,
        notes: "Multi-provider gateway across 300+ models",
    },
    ProviderPreset {
        id: "groq",
        name: "Groq",
        base_url: "https://api.groq.com/openai/v1",
        default_model: "llama-3.3-70b-versatile",
        credential_target: "Seadive/Groq/api_key",
        auth_env_vars: &["GROQ_API_KEY"],
        auth_optional: false,
        notes: "Ultra-low-latency LPU open-weight inference",
    },
    ProviderPreset {
        id: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
        credential_target: "Seadive/DeepSeek/api_key",
        auth_env_vars: &["DEEPSEEK_API_KEY"],
        auth_optional: false,
        notes: "DeepSeek native chat and reasoning models",
    },
    ProviderPreset {
        id: "mistral",
        name: "Mistral AI",
        base_url: "https://api.mistral.ai/v1",
        default_model: "mistral-large-latest",
        credential_target: "Seadive/Mistral/api_key",
        auth_env_vars: &["MISTRAL_API_KEY"],
        auth_optional: false,
        notes: "Mistral chat, coding, and Pixtral vision models",
    },
    ProviderPreset {
        id: "xai",
        name: "xAI (Grok)",
        base_url: "https://api.x.ai/v1",
        default_model: "grok-4.7",
        credential_target: "Seadive/xAI/api_key",
        auth_env_vars: &["XAI_API_KEY"],
        auth_optional: false,
        notes: "xAI Grok text and vision models",
    },
    ProviderPreset {
        id: "together",
        name: "Together AI",
        base_url: "https://api.together.xyz/v1",
        default_model: "meta-llama/Llama-3.3-70B-Instruct-Turbo",
        credential_target: "Seadive/Together/api_key",
        auth_env_vars: &["TOGETHER_API_KEY"],
        auth_optional: false,
        notes: "Serverless open-weight Llama, Qwen, and DeepSeek",
    },
    ProviderPreset {
        id: "ollama",
        name: "Ollama (Local)",
        base_url: "http://localhost:11434/v1",
        default_model: "qwen2.5:7b",
        credential_target: "Seadive/Ollama/api_key",
        auth_env_vars: &["OLLAMA_API_KEY"],
        auth_optional: true,
        notes: "Local self-hosted models (no API key required)",
    },
];

/// Compatible chat/planning model entry discovered from a provider's `/models` endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedModel {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supports_vision: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
}

/// Finds a built-in provider preset by ID, display name, or common alias.
#[must_use]
pub fn find_provider_preset(query: &str) -> Option<&'static ProviderPreset> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    let alias = match q.as_str() {
        "gemini" | "google gemini" | "google-gemini" => "google",
        "claude" | "anthropic claude" => "anthropic",
        "togetherai" | "together ai" | "together-ai" => "together",
        "grok" | "x.ai" => "xai",
        "mistral ai" | "mistralai" => "mistral",
        "ollama local" | "ollama (local)" => "ollama",
        other => other,
    };
    POPULAR_PROVIDERS
        .iter()
        .find(|p| p.id == alias || p.name.eq_ignore_ascii_case(q.as_str()))
}

/// Matches a configured `base_url` back to a built-in provider preset when recognizable.
#[must_use]
pub fn preset_for_base_url(base_url: &str) -> Option<&'static ProviderPreset> {
    let norm = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    if norm.is_empty() {
        return None;
    }
    let target = parse_url_authority(&norm)?;
    POPULAR_PROVIDERS.iter().find(|p| {
        let preset_norm = p.base_url.trim_end_matches('/').to_ascii_lowercase();
        if norm == preset_norm {
            return true;
        }
        parse_url_authority(&preset_norm).is_some_and(|pp| {
            pp.host.eq_ignore_ascii_case(target.host)
                && (!seadive_core::is_loopback_host(target.host) || pp.port == target.port)
        })
    })
}

/// Builds a sanitized Windows Credential Manager target name for a custom saved provider.
#[must_use]
pub fn custom_credential_target(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut last_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("endpoint");
    }
    format!("Seadive/Custom/{slug}/api_key")
}

pub(crate) fn is_anthropic_endpoint(base_url: &str) -> bool {
    extract_url_host(base_url).is_some_and(|h| h.eq_ignore_ascii_case("api.anthropic.com"))
}

fn is_google_openai_endpoint(base_url: &str) -> bool {
    extract_url_host(base_url)
        .is_some_and(|h| h.eq_ignore_ascii_case("generativelanguage.googleapis.com"))
}

fn is_valid_fetch_url(base_url: &str) -> bool {
    is_allowed_provider_url(base_url)
}

pub(crate) fn shared_http_client() -> Result<&'static reqwest::Client, IntelligenceError> {
    static SHARED_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let entry = SHARED_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(5))
            .tcp_nodelay(true)
            .tcp_keepalive(Duration::from_secs(30))
            .http2_adaptive_window(true)
            .http2_keep_alive_interval(Duration::from_secs(15))
            .http2_keep_alive_timeout(Duration::from_secs(10))
            .http2_keep_alive_while_idle(true)
            .build()
            .map_err(|e| format!("failed to build HTTP client: {e}"))
    });
    entry
        .as_ref()
        .map_err(|detail| IntelligenceError::ProviderUnavailable {
            detail: detail.clone(),
        })
}

/// Dedicated HTTP client for large model downloads (longer connect timeout, no total body timeout).
pub(crate) fn download_http_client() -> Result<&'static reqwest::Client, IntelligenceError> {
    static DOWNLOAD_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    let entry = DOWNLOAD_CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(15))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .map_err(|e| format!("failed to build download HTTP client: {e}"))
    });
    entry
        .as_ref()
        .map_err(|detail| IntelligenceError::ProviderUnavailable {
            detail: detail.clone(),
        })
}

/// Queries `{base_url}/models` and returns compatible chat/planning models sorted by ID.
pub async fn fetch_compatible_models(
    base_url: &str,
    api_key: Option<&str>,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<Vec<ListedModel>, IntelligenceError> {
    if cancel.is_cancelled() {
        return Err(IntelligenceError::Cancelled);
    }
    if !is_valid_fetch_url(base_url) {
        return Err(IntelligenceError::ContextError {
            reason: "provider base_url must use https:// (or http:// for localhost/127.0.0.1 only)"
                .to_string(),
        });
    }

    let client = shared_http_client()?;

    let models_url = format!("{}/models", base_url.trim().trim_end_matches('/'));
    let mut req = client.get(&models_url).header(ACCEPT, "application/json");
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        req = req.header(AUTHORIZATION, format!("Bearer {key}"));
    }
    if is_anthropic_endpoint(base_url) {
        req = req.header("anthropic-version", ANTHROPIC_API_VERSION);
    }

    let resp = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(IntelligenceError::Cancelled),
        res = tokio::time::timeout(timeout.max(Duration::from_millis(500)), req.send()) => match res {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                return Err(IntelligenceError::ProviderUnavailable {
                    detail: e.to_string(),
                });
            }
            Err(_) => {
                return Err(IntelligenceError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
        }
    };

    let status = resp.status();
    let body = tokio::select! {
        biased;
        () = cancel.cancelled() => return Err(IntelligenceError::Cancelled),
        res = tokio::time::timeout(timeout.max(Duration::from_millis(500)), resp.text()) => match res {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                return Err(IntelligenceError::ProviderUnavailable {
                    detail: format!("failed reading /models response: {e}"),
                });
            }
            Err(_) => {
                return Err(IntelligenceError::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                });
            }
        }
    };

    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return Err(IntelligenceError::AuthenticationFailed {
            detail: format!("HTTP {}: {}", status.as_u16(), truncate_snippet(&body)),
        });
    }
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(IntelligenceError::RateLimited {
            detail: truncate_snippet(&body),
        });
    }
    if !status.is_success() {
        return Err(IntelligenceError::HttpStatus {
            status: status.as_u16(),
            detail: truncate_snippet(&body),
        });
    }

    parse_compatible_models_response(base_url, &body)
}

#[derive(Deserialize)]
struct RawModelListEnvelope {
    #[serde(default)]
    data: Option<Vec<RawModelEntry>>,
    #[serde(default)]
    models: Option<Vec<RawModelEntry>>,
}

#[derive(Deserialize, Default)]
struct RawModelEntry {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    owned_by: Option<String>,
    #[serde(default, rename = "type")]
    model_type: Option<String>,
    #[serde(default)]
    active: Option<bool>,
    #[serde(default)]
    context_length: Option<u64>,
    #[serde(default)]
    max_context_length: Option<u64>,
    #[serde(default)]
    context_window: Option<u64>,
    #[serde(default)]
    input_modalities: Vec<String>,
    #[serde(default)]
    architecture: Option<RawArchitecture>,
    #[serde(default)]
    capabilities: Option<RawCapabilities>,
    #[serde(default)]
    endpoints: Vec<String>,
}

#[derive(Deserialize, Default)]
struct RawArchitecture {
    #[serde(default)]
    input_modalities: Vec<String>,
    #[serde(default)]
    output_modalities: Vec<String>,
}

#[derive(Deserialize, Default)]
struct RawCapabilities {
    #[serde(default)]
    completion_chat: Option<bool>,
    #[serde(default)]
    vision: Option<bool>,
}

/// Parses OpenAI (`{"data":[...]}`), Google/Mistral/OpenRouter/Anthropic, and Together AI (`[...]`)
/// `/models` payloads, keeping only compatible chat/planning models.
pub fn parse_compatible_models_response(
    base_url: &str,
    raw_json: &str,
) -> Result<Vec<ListedModel>, IntelligenceError> {
    let entries: Vec<RawModelEntry> = if raw_json.trim_start().starts_with('[') {
        serde_json::from_str(raw_json).map_err(|e| IntelligenceError::InvalidModelResponse {
            reason: format!("invalid /models JSON array: {e}"),
        })?
    } else {
        let env: RawModelListEnvelope = serde_json::from_str(raw_json).map_err(|e| {
            IntelligenceError::InvalidModelResponse {
                reason: format!("invalid /models JSON object: {e}"),
            }
        })?;
        env.data
            .or(env.models)
            .ok_or_else(|| IntelligenceError::InvalidModelResponse {
                reason: "provider /models response missing `data` array".to_string(),
            })?
    };

    let strip_google_prefix = is_google_openai_endpoint(base_url);
    let mut seen = HashSet::with_capacity(entries.len());
    let mut models = Vec::with_capacity(entries.len());

    for entry in entries {
        let raw_id = entry.id.trim();
        if raw_id.is_empty() || !is_compatible_chat_entry(&entry) {
            continue;
        }
        let clean_id = if strip_google_prefix {
            raw_id.strip_prefix("models/").unwrap_or(raw_id)
        } else {
            raw_id
        };
        if clean_id.is_empty() || !seen.insert(clean_id.to_string()) {
            continue;
        }

        let supports_vision = infer_vision_support(&entry);
        let display_name = entry
            .display_name
            .or(entry.name)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != clean_id);
        let context_length = entry
            .context_length
            .or(entry.max_context_length)
            .or(entry.context_window);
        let owned_by = entry
            .owned_by
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        models.push(ListedModel {
            id: clean_id.to_string(),
            display_name,
            context_length,
            supports_vision,
            owned_by,
        });
    }

    models.sort_by(|a, b| cmp_ascii_ignore_case(&a.id, &b.id).then_with(|| a.id.cmp(&b.id)));
    Ok(models)
}

fn cmp_ascii_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    for (&ba, &bb) in a.as_bytes().iter().zip(b.as_bytes()) {
        let ord = ba.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

fn is_compatible_chat_entry(entry: &RawModelEntry) -> bool {
    if entry.active == Some(false) {
        return false;
    }
    if let Some(caps) = &entry.capabilities {
        if caps.completion_chat == Some(false) {
            return false;
        }
        if caps.completion_chat == Some(true) {
            return true;
        }
    }
    if let Some(raw_type) = entry.model_type.as_deref() {
        let lower = raw_type.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "embedding"
                | "embeddings"
                | "image"
                | "video"
                | "audio"
                | "tts"
                | "stt"
                | "transcription"
                | "speech"
                | "moderation"
                | "rerank"
        ) {
            return false;
        }
    }
    if let Some(arch) = &entry.architecture
        && !arch.output_modalities.is_empty()
        && !arch
            .output_modalities
            .iter()
            .any(|m| m.eq_ignore_ascii_case("text"))
    {
        return false;
    }
    if !entry.endpoints.is_empty()
        && !entry
            .endpoints
            .iter()
            .any(|ep| ep.to_ascii_lowercase().contains("chat/completions"))
    {
        return false;
    }

    let id_lower = entry.id.trim().to_ascii_lowercase();
    let base_name = id_lower.rsplit('/').next().unwrap_or(id_lower.as_str());
    let non_chat_prefix = [
        "text-embedding-",
        "embedding-",
        "embed-",
        "whisper-",
        "tts-",
        "dall-e-",
        "sora-",
        "omni-moderation-",
        "text-moderation-",
        "babbage-",
        "davinci-",
        "imagen-",
        "veo-",
        "lyria-",
    ];
    if non_chat_prefix.iter().any(|p| base_name.starts_with(p)) {
        return false;
    }
    let non_chat_substr = [
        "embedding",
        "-embed",
        "embed-",
        "whisper",
        "moderation",
        "rerank",
        "realtime-preview",
        "audio-preview",
        "transcribe",
        "image-gen",
        "-tts",
    ];
    !non_chat_substr.iter().any(|s| base_name.contains(s))
}

fn infer_vision_support(entry: &RawModelEntry) -> Option<bool> {
    if let Some(v) = entry.capabilities.as_ref().and_then(|c| c.vision) {
        return Some(v);
    }
    let check_modalities = |mods: &[String]| -> Option<bool> {
        if mods.is_empty() {
            return None;
        }
        Some(
            mods.iter()
                .any(|m| m.to_ascii_lowercase().contains("image")),
        )
    };
    if let Some(arch) = &entry.architecture
        && let Some(v) = check_modalities(&arch.input_modalities)
    {
        return Some(v);
    }
    check_modalities(&entry.input_modalities)
}

fn truncate_snippet(s: &str) -> String {
    const LIMIT: usize = 200;
    let trimmed = s.trim();
    if trimmed.chars().count() <= LIMIT {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(LIMIT).collect();
        out.push_str("...");
        out
    }
}
