# ADR-006: Single-Process Modular Architecture

- **Status:** Accepted
- **Milestone:** M0

## Context

Microservices, local HTTP brokers, or separate database servers add deployment complexity, memory overhead, and failure modes.

## Decision

Build Seadive as a single-process modular Cargo workspace where crates are introduced incrementally as each milestone's subsystem is built.

## Consequences

- Clear compile-time module boundaries (`seadive-core` independent of Windows, network, DB, and TUI).
- Zero background daemon or IPC overhead during M0–M2 development.
