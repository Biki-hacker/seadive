# ADR-001: Rust-First Implementation

- **Status:** Accepted
- **Milestone:** M0

## Context

Seadive targets low idle memory (<=65 MB), fast startup (<500 ms), predictable latency, and safe concurrency while interfacing directly with Windows OS APIs.

## Decision

Implement Seadive in stable Rust (`stable-x86_64-pc-windows-msvc`) organized as an incremental Cargo workspace, minimizing `unsafe` code and preferring standard library and native Windows APIs over heavyweight external runtimes.

## Consequences

- Strong memory safety and strict workspace lints (`unsafe_code = "deny"` by default).
- Fast native executables without external language runtime overhead.
- Requires MSVC Build Tools and Windows SDK on development machines.
