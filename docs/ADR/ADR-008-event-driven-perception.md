# ADR-008: Event-Driven Perception

- **Status:** Proposed
- **Milestone:** M1 / M6 validation

## Context

Continuous full-screen screenshot polling wastes CPU, GPU, and battery while increasing observation latency.

## Decision

Prefer event-driven desktop observation, targeted UI Automation subtree queries, and on-demand Windows Graphics Capture with frame-difference detection.

## Consequences

- Requires validation against target Windows 11 applications during M1 to confirm UIA event reliability across diverse apps.
