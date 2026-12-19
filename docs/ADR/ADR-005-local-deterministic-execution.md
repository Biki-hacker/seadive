# ADR-005: Local Deterministic Execution

- **Status:** Accepted
- **Milestone:** M0 (implemented in M1/M2)

## Context

Desktop actions can be destructive or flaky if executed blindly from unvalidated model predictions.

## Decision

Execute actions through a local deterministic runtime with explicit target validation, permission checks, timeouts, cancellation, observed verification, and bounded recovery.

## Consequences

- High reliability for known UIA controls and saved workflows without unnecessary model round trips.
- Single active desktop-control task at a time to prevent concurrent input interference.
