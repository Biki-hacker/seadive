# ADR-009: CDP Browser Integration

- **Status:** Proposed
- **Milestone:** M4 validation

## Context

Browser UIs frequently expose richer DOM structure via Chrome DevTools Protocol than through OS accessibility trees alone, while requiring Node.js or Playwright as a mandatory runtime dependency conflicts with Seadive's minimal footprint.

## Decision

Use a lightweight native Rust CDP client (WebSocket via Tokio Tungstenite) when an authorized local browser debugging endpoint is available, falling back to UI Automation or visual perception otherwise.

## Consequences

- Must be validated in M4 for browser target discovery, security boundaries (never expose debugging ports to the network), and DOM interaction reliability.
