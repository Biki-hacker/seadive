# ADR-003: Terminal-First Interface

- **Status:** Accepted
- **Milestone:** M0 (TUI expanded later)

## Context

Seadive is an operator runtime where low resource usage, scriptable subcommands, and responsive cancellation matter more than a desktop GUI shell.

## Decision

Expose Seadive through a terminal-first CLI (`clap`) and lightweight terminal UI (`ratatui` + `crossterm` when interactive mode is built), deferring any desktop GUI frontend.

## Consequences

- Low idle footprint and direct CLI diagnostics (`seadive doctor`).
- Interactive state, approval prompts, and cancellation remain decoupled from runtime execution via bounded channels.
