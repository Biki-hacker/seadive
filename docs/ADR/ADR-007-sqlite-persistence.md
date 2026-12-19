# ADR-007: SQLite Persistence

- **Status:** Accepted
- **Milestone:** M0 (implemented in M5)

## Context

Seadive requires durable local storage for sessions, tasks, action audit trails, and reusable workflows without running a separate database server or vector store.

## Decision

Use embedded SQLite with parameterized queries, schema migrations, and locking/recovery handling for local state persistence.

## Consequences

- Single-file local persistence with zero external database setup.
- Secrets and default screenshots are excluded from database records.
