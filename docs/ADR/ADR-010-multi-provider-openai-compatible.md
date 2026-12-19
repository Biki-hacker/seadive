# ADR-010: Multi-Provider OpenAI-Compatible Catalog & Model Discovery

- **Status:** Accepted
- **Milestone:** Post-M6 Open-Source Usability Upgrade

## Context

Previously, Seadive's `OpenAiProvider` was paired with a single hardcoded default (`OpenAI` / `Seadive/OpenAI/api_key` or single `base_url` override) and had no built-in way to discover/list compatible models across providers, switch providers cleanly, or save named custom endpoints (including unauthenticated local model servers such as Ollama, LM Studio, llama.cpp, or vLLM).

For open-source users, hardcoding one provider or forcing manual TOML/URL/target editing creates friction and breaks on real-world OpenAI-compatible API differences across vendors:
- **Together AI** returns a bare top-level JSON array `[...]` from `/v1/models` rather than `{"data": [...]}`.
- **Anthropic Claude's OpenAI compatibility layer** (`https://api.anthropic.com/v1`) requires `anthropic-version: 2023-06-01` on `/v1/models` and supports `json_schema` (`strict: true`) on `/chat/completions`, but rejects `json_object`.
- **Google Gemini's OpenAI compatibility layer** (`https://generativelanguage.googleapis.com/v1beta/openai`) requires `Authorization: Bearer` even on `/models` and may return `models/` prefixes that must be stripped.
- **OpenRouter** exposes rich model metadata (`architecture.input_modalities` / `output_modalities`, `context_length`) without auth on `/api/v1/models`.
- **Local servers** (Ollama on `11434`, LM Studio on `1234`, llama.cpp, vLLM) run on loopback `http://` with no API key required.
- **Reasoning/open-weight endpoints** may reject both `json_schema` and `json_object` `response_format` or wrap preambles in `<think>...</think>`.

## Decision

1. **Curated Top 10 OpenAI-Compatible Presets (`seadive-intelligence::catalog`):**
   Embed metadata for the Top 10 popular OpenAI-compatible providers (`openai`, `google`, `anthropic`, `openrouter`, `groq`, `deepseek`, `mistral`, `xai`, `together`, `ollama`) with verified `base_url`, default model, per-provider Credential Manager target (`Seadive/<Provider>/api_key`), environment variable fallback list, and `auth_optional` flag.
2. **Saved Custom Providers in `config.toml` (`seadive-core`):**
   Extend `IntelligenceConfig` with `preset`, `auth_optional`, and `custom_providers: Vec<CustomProviderProfile>` plus atomic `save_config` validation (rejecting any TOML key matching secret patterns and confining plain `http://` to loopback hosts). Custom API keys are never persisted in `config.toml` or SQLite; optional keys go only to Windows Credential Manager under `Seadive/Custom/<slug>/api_key`.
3. **Resilient Live `/models` Discovery & 3-State Planner Schema Fallback (`seadive-intelligence`):**
   - `fetch_compatible_models` & `parse_compatible_models_response` handle `{"data": [...]}`, `{"models": [...]}`, and bare `[...]`, filter out non-chat/embedding/audio/image-only/inactive models, strip `models/` prefixes, extract context length & vision capability hints, and send `anthropic-version: 2023-06-01` for Anthropic hosts.
   - `OpenAiProvider` omits `Authorization` when `auth_optional` or loopback URL has no key, degrades `response_format` across 3 states (`json_schema` -> `json_object` -> omitted), strips leading `<think>...</think>` blocks in JSON parsing, and sets `User-Agent: seadive/<version>`.
4. **CLI & Interactive TUI `[F9]` / `Ctrl+P` UX (`seadive-cli`):**
   Add `seadive provider {list, models, use, add, remove}`, `seadive models`, `--provider` on `seadive credentials`, and an interactive TUI modal (`[F9]` / `Ctrl+P`) to browse presets + custom providers, save custom endpoints (with optional key), search listed `/models` (with `[Tab]` manual fallback), and hot-swap + warm the active runtime client without restarting Seadive.

## Consequences

- Zero new workspace crates or dependencies were needed.
- Existing single-provider configs and `OPENAI_API_KEY` / `SEADIVE_API_KEY` workflows remain 100% backwards-compatible.
- Any OpenAI-compatible provider beyond the Top 10 (cloud or local) can be registered in seconds via CLI or TUI while maintaining strict Credential Manager isolation and HTTPS/loopback guarantees.
