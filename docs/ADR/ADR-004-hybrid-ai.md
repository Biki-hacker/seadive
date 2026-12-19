# ADR-004: Hybrid AI Architecture

- **Status:** Accepted
- **Milestone:** M0 (implemented in M3)

## Context

Pure vision-based LLM loops are slow and costly for routine desktop controls, while purely scripted automation cannot resolve ambiguity or unfamiliar interfaces.

## Decision

Use a provider-independent `IntelligenceProvider` abstraction combining deterministic local execution, lightweight accessibility/OCR inspection, cloud reasoning, and on-demand visual fallback.

## Consequences

- Model outputs are always treated as untrusted data and validated against typed action schemas before authorization and execution.
- Secrets remain in Windows Credential Manager, never in `config.toml` or SQLite.
