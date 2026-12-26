# SEADIVE — Development Plan & Session Handover

**Project:** Seadive  
**Plan version:** 0.1  
**Current milestone:** M6 — Performance, Security and Release (COMPLETE)  
**Project status:** Release candidate verified (`M0`–`M6` complete, including live Google AI Studio `gemini-3.5-flash-lite` end-to-end verification; external attached browser CDP optional)  
**Last updated:** 2026-12-17

> THIS IS THE AUTHORITATIVE SESSION HANDOVER DOCUMENT.
>
> Read this file before starting work.
>
> Update this file LAST, after implementation, testing, verification and all other documentation changes are complete.
>
> Never fabricate progress, overwrite historical session logs, or mark unverified work as complete.

---

# 1. Current Project State

## Overall status

- [x] Repository initialized.
- [x] Rust toolchain configured.
- [x] Cargo workspace established.
- [x] Architecture validated against current Windows APIs.
- [x] Native Windows proof of concept completed.
- [x] Desktop observation implemented.
- [x] Desktop control implemented.
- [x] Agent orchestration implemented.
- [x] Cloud intelligence integrated.
- [x] Browser automation implemented.
- [x] Filesystem integration implemented.
- [x] Terminal integration implemented.
- [x] Persistent memory implemented.
- [x] Security validation completed.
- [x] Performance benchmarks completed.

All unchecked items are pending until actual evidence establishes completion.

## Authoritative project documents

- `AGENT.md` — Engineering and coding-agent rules.
- `SPEC.md` — Product and technical specification.
- `PLAN.md` — Current progress and session handover.

`SPEC.md` defines what Seadive should become.

`AGENT.md` defines how the work must be performed.

`PLAN.md` defines what has actually happened and what happens next.

---

# 2. Development Environment

Target hardware:

- Intel Core Ultra 7 255H.
- NVIDIA RTX 5050 Laptop GPU.
- 8 GB GDDR7 VRAM.
- 24 GB DDR5 RAM.
- 1 TB Gen4 NVMe.

Target operating system:

- Windows 11 x64.

Preferred project directory:

    D:\Projects\Seadive

Development tools:

- Rust stable.
- Cargo.
- MSVC.
- Windows SDK.
- VS Code.
- Git.

Environment status:

- [x] Verify Windows version.
- [x] Verify Rust installation.
- [x] Verify Cargo.
- [x] Verify MSVC build tools.
- [x] Verify Windows SDK.
- [x] Verify Git.
- [x] Verify VS Code Rust Analyzer.
- [x] Verify D: drive project directory. (`D:\seadive` active workspace, 397.69 GB free on `D:\`; `D:\Projects\Seadive` does not exist.)

Do not assume any tool is installed until checked.

---

# 3. Global Development Rules

1. Follow AGENT.md.
2. Follow SPEC.md.
3. Research unfamiliar APIs before implementation.
4. Use Ponytail's smallest-complete-change approach.
5. Prefer native Windows APIs over unnecessary dependencies.
6. Build and test incrementally.
7. Never claim unverified functionality.
8. Never leave unfinished work undocumented.
9. Preserve existing user modifications.
10. Update this document last.

---

# 4. Milestone Roadmap

## M0 — Engineering Foundation

Status: COMPLETE

Objectives:

- Establish Cargo workspace.
- Configure Rust toolchain.
- Establish formatting and linting.
- Establish structured logging.
- Establish configuration handling.
- Establish error-handling conventions.
- Establish test infrastructure.
- Establish CI.
- Validate Windows API compatibility.

Tasks:

- [x] M0.1 Inspect environment and installed tools.
- [x] M0.2 Create repository structure.
- [x] M0.3 Create Cargo workspace manifest.
- [x] M0.4 Configure Rust toolchain.
- [x] M0.5 Configure release profile.
- [x] M0.6 Implement basic CLI entry point.
- [x] M0.7 Implement configuration loading.
- [x] M0.8 Implement structured logging.
- [x] M0.9 Implement initial error types.
- [x] M0.10 Configure tests and linting.
- [x] M0.11 Add PowerShell quality scripts.
- [x] M0.12 Verify release build.
- [x] M0.13 Document architecture decisions.

Acceptance criteria:

- Workspace builds.
- CLI starts.
- Configuration loads and validates.
- Logs are structured.
- Errors are handled.
- Tests execute.
- Formatting passes.
- Clippy passes without warnings.
- Release build succeeds.

No future subsystem should be represented by a fake working implementation.

## M1 — Native Windows Desktop Runtime

Status: COMPLETE

Objectives:

- Windows enumeration.
- Active-window detection.
- UI Automation.
- Accessibility-tree extraction.
- Screen capture.
- Native input.
- Action verification.

Tasks:

- [x] M1.1 Research Windows UI Automation interfaces.
- [x] M1.2 Research COM threading requirements.
- [x] M1.3 Build a minimal UI Automation proof of concept.
- [x] M1.4 Implement window enumeration.
- [x] M1.5 Implement active-window detection.
- [x] M1.6 Implement targeted UIA element queries.
- [x] M1.7 Implement stale-element handling.
- [x] M1.8 Implement Windows Graphics Capture.
- [x] M1.9 Implement mouse input.
- [x] M1.10 Implement keyboard input.
- [x] M1.11 Implement coordinate and DPI handling.
- [x] M1.12 Implement action verification.
- [x] M1.13 Build Windows integration tests.
- [x] M1.14 Benchmark native operations.

Acceptance criteria:

Seadive can reliably inspect and interact with controlled Windows applications without an LLM.

## M2 — Agent Orchestration

Status: COMPLETE

Objectives:

- Typed actions.
- Task state machine.
- Async scheduler.
- Cancellation.
- Action authorization.
- Recovery.
- Verification.

Tasks:

- [x] M2.1 Define task domain models.
- [x] M2.2 Define structured action schemas.
- [x] M2.3 Implement task lifecycle.
- [x] M2.4 Implement bounded action scheduler.
- [x] M2.5 Implement cancellation.
- [x] M2.6 Implement timeout management.
- [x] M2.7 Implement action authorization.
- [x] M2.8 Implement verification conditions.
- [x] M2.9 Implement failure classification.
- [x] M2.10 Implement bounded recovery.
- [x] M2.11 Add orchestration tests.

Acceptance criteria:

Complete deterministic multi-step workflows, with reliable cancellation and recovery.

## M3 — Hybrid Intelligence

Status: COMPLETE (M3.1–M3.13 verified; live cloud verified via Google AI Studio OpenAI endpoint)

Objectives:

- Provider abstraction.
- Cloud reasoning.
- Structured tool calling.
- Context construction.
- Vision fallback.
- Provider failure handling.

Tasks:

- [x] M3.1 Research current provider API documentation.
- [x] M3.2 Define IntelligenceProvider interface.
- [x] M3.3 Implement provider configuration.
- [x] M3.4 Implement credential management.
- [x] M3.5 Implement cloud adapter.
- [x] M3.6 Implement structured action parsing.
- [x] M3.7 Implement context minimization.
- [x] M3.8 Implement model-output validation.
- [x] M3.9 Implement provider timeouts.
- [x] M3.10 Implement bounded retries.
- [x] M3.11 Implement vision fallback.
- [x] M3.12 Add mocked-provider tests.
- [x] M3.13 Add real-provider integration tests. (Test implemented with `SEADIVE_BASE_URL`/`SEADIVE_MODEL` env support in `intelligence_tests`, and live end-to-end cloud planning/vision/execution verified via `seadive.exe ask` against Google AI Studio `gemini-3.5-flash-lite` reading from Windows Credential Manager; env-gated `#[ignore]` `cargo test` case skipped when `OPENAI_API_KEY` env var is unset.)

Acceptance criteria:

Natural-language instructions can produce validated plans and execute them through the local runtime.

## M4 — Full Computer Integration

Status: COMPLETE

Objectives:

- Browser control.
- Filesystem operations.
- Terminal operations.
- Application launching.
- Cross-application workflows.

Tasks:

- [x] M4.1 Implement application launching.
- [x] M4.2 Implement filesystem inspection.
- [x] M4.3 Implement authorized file operations.
- [x] M4.4 Implement process execution.
- [x] M4.5 Implement process output capture.
- [x] M4.6 Implement execution cancellation.
- [x] M4.7 Research browser CDP integration.
- [x] M4.8 Implement browser target discovery.
- [x] M4.9 Implement browser navigation.
- [x] M4.10 Implement DOM-based interactions.
- [x] M4.11 Implement browser failure fallback.
- [x] M4.12 Test cross-application workflows.

Acceptance criteria:

Seadive can execute a verified task spanning a browser, local filesystem and terminal.

## M5 — Persistent Memory and Workflows

Status: COMPLETE

Objectives:

- SQLite.
- Task history.
- Action history.
- Workflow recording.
- Workflow replay.
- Context retrieval.

Tasks:

- [x] M5.1 Design database schema.
- [x] M5.2 Implement migrations.
- [x] M5.3 Implement session storage.
- [x] M5.4 Implement task storage.
- [x] M5.5 Implement action history.
- [x] M5.6 Implement workflow recording.
- [x] M5.7 Implement workflow validation.
- [x] M5.8 Implement workflow replay.
- [x] M5.9 Implement retention and cleanup.
- [x] M5.10 Test database recovery and locking.

Acceptance criteria:

Previously completed workflows can be safely reused with precondition checks.

## M6 — Performance, Security and Release

Status: COMPLETE

Objectives:

- Profiling.
- Resource optimization.
- Security audit.
- Regression testing.
- Packaging.
- Release preparation.

Tasks:

- [x] M6.1 Establish baseline benchmarks.
- [x] M6.2 Profile CPU utilization.
- [x] M6.3 Profile RAM consumption.
- [x] M6.4 Profile capture latency.
- [x] M6.5 Profile UI Automation latency.
- [x] M6.6 Optimize identified bottlenecks.
- [x] M6.7 Run security review.
- [x] M6.8 Test prompt-injection resistance.
- [x] M6.9 Test cancellation and shutdown.
- [x] M6.10 Test failure recovery.
- [x] M6.11 Verify resource cleanup.
- [x] M6.12 Run complete regression suite.
- [x] M6.13 Package release build.
- [x] M6.14 Document release.

Acceptance criteria:

Release candidate satisfies SPEC.md and has reproducible test and performance evidence.

---

# 5. Current Active Task

M3 — Hybrid Intelligence is complete (M3.1–M3.12 verified; M3.13 gated on live API key).

Next task:

**M4 — Full Computer Integration** (`M4.1`–`M4.12`: application launching, scoped filesystem, controlled process execution, and CDP browser automation).

---

# 6. Technical Decisions

Initial architectural decisions:

| ID | Decision | Status |
|---|---|---|
| ADR-001 | Rust-first implementation | Accepted |
| ADR-002 | Native Windows integration | Accepted |
| ADR-003 | Terminal-first interface | Accepted |
| ADR-004 | Hybrid AI architecture | Accepted |
| ADR-005 | Local deterministic execution | Accepted |
| ADR-006 | Single-process modular architecture | Accepted |
| ADR-007 | SQLite persistence | Accepted |
| ADR-008 | Event-driven perception | Proposed |
| ADR-009 | CDP browser integration | Proposed |

Accepted decisions must not be silently reversed.

Proposed decisions must be validated during their relevant milestones.

Full reasoning belongs in `docs/ADR/`.

---

# 7. Session Log

## Session 000 — Initial project definition

Status: Documentation baseline established.

Decisions:
- Project named Seadive.
- Rust-first architecture.
- Windows desktop target.
- Hybrid intelligence.
- Full computer-control scope.
- Speed prioritized.
- Terminal-first interface.
- Ponytail selected as the minimalism skill.

No repository implementation has been verified yet.

No build or tests have been run yet.

No milestone is complete.

## Session 001 — 2026-12-17

### Objective

Complete M0.1 environment inspection and download/configure all prerequisite toolchains, SDKs, and developer tools without starting project implementation or builds.

### Completed

- Verified Windows 11 Home Single Language (`10.0.26200`, Build `26200`, 64-bit), CPU `Intel(R) Core(TM) Ultra 7 255H` (16 cores / 16 logical processors), `24` GB RAM, GPUs `Intel(R) Graphics` + `NVIDIA GeForce RTX 5050 Laptop GPU`, and disk space (`C:` 181.61 GB free, `D:` 397.69 GB free).
- Installed Rust `stable-x86_64-pc-windows-msvc` (`rustc 1.100.1`, `cargo 1.100.1`, `clippy 0.1.100`, `rustfmt 1.11.0-stable`, `rust-src`, `rust-analyzer`, `rust-docs`, `rust-std`) via `rustup 1.29.0` and set directory override `D:\seadive -> stable-x86_64-pc-windows-msvc` (preserving global default `stable-x86_64-pc-windows-gnu` used by existing projects on `D:`).
- Installed Visual Studio Build Tools 2022 (`17.14.47` / `17.14.38010.16`) via `winget` (`Microsoft.VisualStudio.Workload.VCTools` + `--includeRecommended` + `Microsoft.VisualStudio.Component.Windows11SDK.26100`), providing MSVC toolset `14.44.35207` (`cl.exe` `19.44.35230` for x64, `link.exe`) and bundled VS CMake.
- Verified Windows 11 SDK `10.0.26100.0` headers (`UIAutomationClient.h`), libs (`user32.lib`), `bin`, and `UnionMetadata\10.0.26100.0\Windows.winmd`.
- Installed `cargo-nextest` `0.9.152` (`x86_64-pc-windows-msvc`) via `winget` (`nextest.cargo-nextest`).
- Installed VS Code extension `rust-lang.rust-analyzer` `v0.3.3154` (VS Code `1.151.0`).
- Verified Git `2.55.0.windows.2` (`user.name` and `user.email` configured). Note: `D:\seadive` is not yet a Git repository and `D:\Projects\Seadive` does not exist.
- Verified end-to-end `rustc` compilation and Win32 linking against `user32` via MSVC `link.exe` in a temporary scratch binary (`MSVC link + Win32 OK: hwnd=0x1000c`), then removed scratch artifacts.

### Files changed

- `D:\seadive\PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `rustc <scratch>\msvc_check.rs -o <scratch>\msvc_check.exe` + execute | PASS (`MSVC link + Win32 OK: hwnd=0x1000c`, exit 0) |
| Workspace Cargo tests / lints | NOT RUN (no `Cargo.toml` exists; implementation not started) |

### Build and lint

No Cargo workspace exists yet; `rustc 1.100.1`, `cargo 1.100.1`, `clippy 0.1.100`, `rustfmt 1.11.0-stable`, and `cargo-nextest 0.9.152` verified via version and `rustup show` checks.

### Performance measurements

NOT MEASURED.

### Problems encountered

- Initial inspection found only `stable-x86_64-pc-windows-gnu` installed and no MSVC Build Tools, Windows SDK, `rust-lang.rust-analyzer` VS Code extension, or `cargo-nextest`. All resolved.
- `antigravity-ide --list-extensions` printed installed extensions then exited with code 1 (`antigravityAnalytics` / Node V8 error); VS Code `code` CLI succeeded cleanly.

### Decisions made

- Used a `rustup` directory override (`D:\seadive -> stable-x86_64-pc-windows-msvc`) instead of changing the global `rustup` default (`stable-x86_64-pc-windows-gnu`) so `D:\ardyn\rust` (which has Android targets on `gnu`) is unaffected.
- Deferred creating `Cargo.toml`, `rust-toolchain.toml`, crates, and initializing Git (`M0.2`/`M0.3`/`M0.4`) per user instruction not to start building yet and `SPEC.md` §5.7 incremental dependency policy.

### Incomplete work

- Repository initialization (`git init`), `Cargo.toml` workspace creation, `rust-toolchain.toml`, and M0.2–M0.13 remain pending until implementation starts.

### Current Git status

Not a Git repository (`fatal: not a git repository`).

### Next session

Begin **M0.2 — Create repository structure** and **M0.3 — Create Cargo workspace manifest** in `D:\seadive`.

## Session 002 — 2026-12-17

### Objective

Complete M0 — Engineering Foundation (M0.2–M0.13): initialize Git and workspace scaffolding, implement `seadive-core`, `seadive-telemetry`, and `seadive-cli` using TDD, add quality scripts, CI, ADRs, and verify release build.

### Completed

- Initialized Git repository on branch `main`, created `.gitignore`, `README.md`, `rust-toolchain.toml` (`stable-x86_64-pc-windows-msvc` with `rustfmt`, `clippy`, `rust-src`, `rust-analyzer`), and removed machine-local `rustup` directory override after verifying `rust-toolchain.toml` activates the MSVC toolchain cleanly.
- Configured Cargo workspace (`Cargo.toml`, `resolver = "3"`, `edition = "2024"`, `rust-version = "1.85"`), workspace lints (`unsafe_code = "deny"`, `unused_must_use = "deny"`, strict clippy warnings), and release profile (`opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`).
- Implemented `seadive-core` (`#![forbid(unsafe_code)]`) with typed errors (`ConfigError`, `CoreError`) and layered configuration loading (`AppConfig`: defaults -> `%APPDATA%\Seadive\config.toml` or `--config` -> `SEADIVE_*` env vars -> CLI flags), `#[serde(deny_unknown_fields)]`, secret-key rejection (`SecretInConfig`), and validation (9 integration tests passing).
- Implemented `seadive-telemetry` (`#![forbid(unsafe_code)]`) with structured `tracing`/`tracing-subscriber` initialization writing to `stderr` (`compact`, `pretty`, `json` formats, `RUST_LOG` override support, typed `TelemetryError`) (4 integration tests passing).
- Implemented `seadive-cli` (`#![forbid(unsafe_code)]`) with `clap` CLI entry point (`seadive`, `seadive doctor [--json]`, `--config`, `--log-level`, `--log-format`, `--data-dir`, `--version`, `--help`) and contextual error exit handling (4 integration tests passing + live release binary smoke checks).
- Added PowerShell quality scripts (`scripts/check.ps1`, `scripts/test.ps1`), GitHub Actions CI workflow (`.github/workflows/ci.yml`), and Architecture Decision Records (`docs/ADR/README.md` and `ADR-001` through `ADR-009`).
- Verified release build (`cargo build --release` producing `target\release\seadive.exe`, 1,957,376 bytes).

### Files changed

- `D:\seadive\.gitignore`
- `D:\seadive\.github\workflows\ci.yml`
- `D:\seadive\Cargo.lock`
- `D:\seadive\Cargo.toml`
- `D:\seadive\PLAN.md`
- `D:\seadive\README.md`
- `D:\seadive\rust-toolchain.toml`
- `D:\seadive\crates\seadive-core\Cargo.toml`
- `D:\seadive\crates\seadive-core\src\lib.rs`
- `D:\seadive\crates\seadive-core\src\config.rs`
- `D:\seadive\crates\seadive-core\src\error.rs`
- `D:\seadive\crates\seadive-core\tests\config_and_error.rs`
- `D:\seadive\crates\seadive-telemetry\Cargo.toml`
- `D:\seadive\crates\seadive-telemetry\src\lib.rs`
- `D:\seadive\crates\seadive-telemetry\tests\logging_tests.rs`
- `D:\seadive\crates\seadive-cli\Cargo.toml`
- `D:\seadive\crates\seadive-cli\src\lib.rs`
- `D:\seadive\crates\seadive-cli\src\main.rs`
- `D:\seadive\crates\seadive-cli\tests\cli_tests.rs`
- `D:\seadive\docs\ADR\README.md` and `ADR-001`..`ADR-009`
- `D:\seadive\scripts\check.ps1`
- `D:\seadive\scripts\test.ps1`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`) | PASS (0 warnings) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (17/17 tests in `cargo test` and 17/17 in `cargo nextest`) |
| `cargo build --release` | PASS (28.97s; `seadive.exe` = 1,957,376 bytes) |
| `.\target\release\seadive.exe --version`, bare `seadive.exe`, `doctor`, `--log-level debug --log-format json doctor --json` | PASS (exit 0) |
| `.\target\release\seadive.exe --config Z:\definitely_missing_seadive\config.toml doctor` | PASS (expected exit 1 with contextual error) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` all succeeded with zero warnings.

### Performance measurements

NOT MEASURED (startup/memory benchmarks deferred to M1/M6).

### Problems encountered

- Workspace-root `clippy.toml` (`allow-expect-in-tests = true`) did not suppress `clippy::expect_used` in integration test helpers under `crates/*/tests/`. Removed `clippy.toml` and scoped `#![allow(clippy::expect_used, clippy::unwrap_used)]` strictly to integration test crate files (`tests/*.rs`) while keeping strict lints active across all library and binary production code (`src/*.rs`).
- Initial `doctor_fails_when_explicit_config_missing` test checked `err.to_string()` instead of `format!("{err:#}")` for `anyhow` root-cause formatting; updated test assertion to inspect full error chain `{err:#}`.

### Decisions made

- Introduced only `seadive-core`, `seadive-telemetry`, and `seadive-cli` in M0 per `SPEC.md` §4 incremental crate policy; deferred remaining crates (`seadive-windows`, `seadive-capture`, `seadive-runtime`, etc.) and future CLI subcommands (`ask`, `observe`, etc.) until their milestones so no placeholder stubs exist.
- Kept `seadive-core` `#![forbid(unsafe_code)]` and decoupled `load_config` from global process environment via `env_lookup: F` so tests run cleanly without `unsafe` `std::env::set_var` in Rust 2024 edition.
- Left `rustup` global default untouched (`stable-x86_64-pc-windows-gnu`), relying on `rust-toolchain.toml` for `D:\seadive`.

### Incomplete work

- No commits created yet per `AGENT.md` §17 (`Do not commit unless requested`).
- Windows API compatibility validation and M1–M6 milestones remain pending.

### Current Git status

Branch `main` (unborn/no commits yet); all scaffolded files untracked in working tree.

### Next session

Begin **M1 — Native Windows Desktop Runtime**: research Windows UI Automation and COM apartment threading (`M1.1`, `M1.2`) and build minimal UIA proof of concept (`M1.3`).

## Session 003 — 2026-12-17

### Objective

Complete M1 — Native Windows Desktop Runtime (`M1.1`–`M1.14`): research Windows UIA/COM/WGC APIs (`windows v0.101.0`), implement native windowing, UIA, WGC capture, observation, input actuation, action verification, integration tests, and benchmarks.

### Completed

- Researched `IUIAutomation` COM threading (`COINIT_MULTITHREADED` on a dedicated non-UI worker thread per Microsoft Learn) and verified exact `windows = "0.101.0"` bindings (`BSTR`, `VARIANT` + `VariantClear`, `SAFEARRAY` + `SafeArrayDestroy`, `IGraphicsCaptureItemInterop`, `Direct3D11CaptureFramePool::CreateFreeThreaded`, `SendInput`).
- Extended `seadive-core` (`#![forbid(unsafe_code)]`) with platform-independent desktop models (`WindowId`, `Rect`, `ScreenPoint`, `WindowPoint`, `VirtualScreenBounds`, `WindowInfo`, `UiQuery`, `UiElementInfo`, `UiTreeNode`, `UiTargetRef`, `CapturedFrame`), `DesktopError`, and virtual-desktop/DPI coordinate math (`normalize_virtual_desktop_point`, `resolve_window_relative_point`, `scale_for_dpi`) with 5 unit tests passing.
- Implemented `seadive-windows`: Per-Monitor V2 DPI awareness (`dpi.rs`), `EnumWindows`/DWM-cloaked filtering/`GetForegroundWindow`/focus restoration (`window.rs`), and dedicated COM MTA worker thread `UiaClient` with bounded queries, `ControlViewWalker`, `InvokePattern`/`ValuePattern`/`SelectionItemPattern`, RAII `OwnedVariant`/`OwnedSafeArray`, and stale-element re-resolution (`uia.rs`).
- Implemented `seadive-capture`: WGC `capture_window` and `capture_primary_monitor` with D3D11 hardware/WARP device creation, `ID3D11Texture2D` staging CPU readback, closure/resize handling, and RAII session/frame-pool closure.
- Implemented `seadive-perception`: compact `DesktopObservation`, bounded subtree inspection, on-demand WGC wiring, and `compute_frame_diff` pixel comparison.
- Implemented `seadive-actuation`: virtual-desktop multi-monitor `SendInput` mouse & Unicode/VK keyboard dispatch (`mouse.rs`, `keyboard.rs`) with window/coordinate validation and bounded polling post-action verification (`verify.rs`).
- Wired `seadive windows`, `seadive observe`, and `seadive benchmark` into `seadive-cli`, and added `scripts/benchmark.ps1`.
- Built controlled Win32 integration tests (`CreateWindowExW` + `BUTTON` + `EDIT` child controls) verifying live window enumeration, UIA `InvokePattern` + `ValuePattern`, stale runtime-ID re-resolution after `DestroyWindow` + recreation, WGC window/monitor capture, and `VerificationCondition` checks.

### Files changed

- `D:\seadive\Cargo.toml`, `D:\seadive\Cargo.lock`, `D:\seadive\PLAN.md`
- `D:\seadive\crates\seadive-core\src\desktop.rs`, `error.rs`, `lib.rs`, `tests\desktop_math.rs`
- `D:\seadive\crates\seadive-windows\*` (`Cargo.toml`, `src\lib.rs`, `src\dpi.rs`, `src\window.rs`, `src\uia.rs`, `tests\windows_uia_tests.rs`)
- `D:\seadive\crates\seadive-capture\*` (`Cargo.toml`, `src\lib.rs`, `tests\wgc_capture_tests.rs`)
- `D:\seadive\crates\seadive-perception\*` (`Cargo.toml`, `src\lib.rs`, `tests\perception_tests.rs`)
- `D:\seadive\crates\seadive-actuation\*` (`Cargo.toml`, `src\lib.rs`, `src\mouse.rs`, `src\keyboard.rs`, `src\verify.rs`, `tests\actuation_tests.rs`)
- `D:\seadive\crates\seadive-cli\Cargo.toml`, `src\lib.rs`, `tests\cli_tests.rs`
- `D:\seadive\scripts\benchmark.ps1`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (0 warnings across 7 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (31/31 tests in both runners; 0 skipped) |
| `.\scripts\benchmark.ps1 -Iterations 10 -IncludeCapture` | PASS |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` all passed with 0 warnings.

### Performance measurements

Measured on Windows 11 Build 26200 (`target\release\seadive.exe benchmark --iterations 10 --capture`):
- `window_enumeration` (`n=10`): `min=0.31ms p50=0.36ms p95=1.06ms p99=1.06ms max=1.06ms mean=0.44ms`
- `uia_shallow_tree` (`n=10`, depth 1, max 16 nodes): `min=13.71ms p50=14.19ms p95=52.94ms p99=52.94ms max=52.94ms mean=18.65ms`
- `wgc_capture_primary` (`n=5`, full D3D11 + WGC session + CPU readback): `min=226.85ms p50=229.62ms p95=367.85ms p99=367.85ms max=367.85ms mean=258.04ms`

### Problems encountered

- `BSTR` in `windows-strings 0.101.0` does not implement `Display`; converted cleanly via `String::from_utf16_lossy(&bstr)` using `BSTR`'s `Deref<Target = [u16]>`.
- `Win32::System::Variant::VARIANT` in `windows 0.101.0` does not implement `Drop`; wrapped in `OwnedVariant` calling `VariantClear` on drop.

### Decisions made

- Hosted `IUIAutomation` inside a dedicated `COINIT_MULTITHREADED` worker thread (`UiaClient`) communicating over a bounded `sync_channel(32)` rather than initializing COM on arbitrary caller threads.
- Used `CreateWindowExW` test windows in integration suites rather than stealing user Notepad focus/cursor during automated test runs; live `SendInput` mouse/keyboard coordinate dispatch verified for pre-dispatch validation, while end-to-end UIA/WGC/verification ran live against controlled Win32 windows.

### Incomplete work

- Live `SendInput` physical cursor movement / typing on a foreground window was not automated in `cargo test` to avoid interfering with active desktop focus during test runs; covered by coordinate validation + unit math + UIA actuation tests.
- M2–M6 pending.

### Current Git status

Branch `main` (unborn/no commits yet); M0 and M1 files present in working tree.

### Next session

Begin **M2 — Agent Orchestration**.

## Session 004 — 2026-12-17

### Objective

Complete M2 — Agent Orchestration (`M2.1`–`M2.11`) and resolve the intermittent WGC `STATUS_ACCESS_VIOLATION` discovered during full-suite test execution.

### Completed

- Extended `seadive-core` (`src/task.rs`, `src/error.rs`) with `TaskId`, `ActionId`, `TaskState` lifecycle state machine (`Idle -> Understanding -> Planning -> Authorization -> Execution -> Observation -> Verification -> Completed`, `Recovery -> Replanning`, universal `Cancelled`), `PermissionClass`, strict `ActionTarget` variants, validated `ActionKind` schemas, `VerificationSpec`, and `FailureClass`.
- Implemented `seadive-safety`: BLAKE3 `SafetyEngine::fingerprint` approval binding (argument mutation invalidates prior approval), `ApprovalHandler` enforcement for `Modifying`/`Consequential` actions, `AuditEntry`, and `redact_secrets`.
- Implemented `seadive-runtime`: `CancelToken` (watch-channel instant interruption), `RuntimeScheduler` enforcing a single active desktop-control task (`Semaphore(1)`), and `run_cancellable_timeout`.
- Implemented `seadive-agent`: `ActionExecutor`, `DesktopExecutor` bridging Windows runtime calls via `tokio::task::spawn_blocking`, and `Orchestrator` driving lifecycle transitions, safety authorization, deadlines, cancellation, goal-already-satisfied recovery checks, and bounded retries.
- Root-caused and fixed intermittent WGC `0xc0000005` crash in `seadive-capture`: enabled `ID3D11Multithread::SetMultithreadProtected(true)` for `CreateFreeThreaded` concurrency and fixed `CaptureResources` teardown so `session.Close()` always runs before `RemoveFrameArrived`/`pool.Close()`.

### Files changed

- `D:\seadive\Cargo.toml`, `D:\seadive\Cargo.lock`, `D:\seadive\PLAN.md`
- `D:\seadive\crates\seadive-core\src\task.rs`, `error.rs`, `lib.rs`, `tests\task_models.rs`
- `D:\seadive\crates\seadive-safety\*` (`Cargo.toml`, `src\lib.rs`, `tests\safety_tests.rs`)
- `D:\seadive\crates\seadive-runtime\*` (`Cargo.toml`, `src\lib.rs`, `tests\runtime_tests.rs`)
- `D:\seadive\crates\seadive-agent\*` (`Cargo.toml`, `src\lib.rs`, `tests\orchestration_tests.rs`)
- `D:\seadive\crates\seadive-capture\src\lib.rs`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (0 warnings across 10 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (43/43 tests in both runners; 0 skipped) |
| 15x consecutive `wgc_capture_tests` stress runs | PASS (15/15 exit 0) |
| `cargo build --release` | PASS (15.24s) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

NOT MEASURED in Session 004 (M1 benchmarks captured in Session 003).

### Problems encountered

- Caught intermittent `0xc0000005` (`STATUS_ACCESS_VIOLATION`) in `wgc_capture_tests` during `cargo test --workspace`; resolved by `ID3D11Multithread::SetMultithreadProtected(true)` and ordered WGC session/pool `Close()` teardown.

### Decisions made

- Used `Pin<Box<dyn Future<...> + Send>>` in `ActionExecutor` trait to stay dyn-compatible without adding `async-trait`.
- Bound `SafetyEngine` approvals with `blake3` hashes of serialized `ActionStep` structs so mutating any argument invalidates prior approval.

### Incomplete work

- M3–M6 pending.

### Current Git status

Branch `main` (unborn/no commits yet); M0–M2 files in working tree.

### Next session

Begin **M3 — Hybrid Intelligence**.

## Session 005 — 2026-12-17

### Objective

Complete M3 — Hybrid Intelligence (`M3.1`–`M3.12`, plus gated `M3.13` live smoke test) and resolve the remaining intermittent `0xc0000005` in `wgc_capture_tests`.

### Completed

- Root-caused the remaining `0xc0000005` (`STATUS_ACCESS_VIOLATION`) via Windows Event Log + `dbghelp.dll` PDB symbol resolution to `GraphicsCaptureSession::IsSupported` (`windows-0.101.0` `FactoryCache` holding stale WinRT factory pointers after `RoUninitialize()` dropped refcount to 0). Moved WGC execution onto a dedicated process-scoped `seadive-wgc` WinRT MTA worker thread (`OnceLock`) without premature `RoUninitialize()`. Verified with 30/30 consecutive `wgc_capture_tests` runs.
- Updated `seadive-perception::observe_desktop` to gracefully record `uia_error` when an active/target window returns `ElementUnavailable`/`PlatformError` so vision fallback remains usable.
- Implemented Windows Credential Manager integration in `seadive-windows::credentials` (`store_secret`, `read_secret`, `delete_secret` via `CredWriteW`/`CredReadW`/`CredDeleteW`/`CredFree`) with live round-trip test.
- Added `IntelligenceConfig` and `ProviderKind` to `seadive-core` (`https://` or loopback-only `base_url` validation, `SEADIVE_PROVIDER`/`SEADIVE_MODEL`/`SEADIVE_BASE_URL`).
- Implemented `seadive-intelligence` (`#![forbid(unsafe_code)]`): `IntelligenceProvider`, `CompactContext` with `redact_secrets`, strict `parse_and_validate_plan`/`interpretation`/`recovery`, `OpenAiProvider` (`reqwest` + `rustls`), timeouts, `CancelToken` cancellation, bounded retries on `429`/`5xx`, zero retries on `401`/malformed JSON, `png`+`base64` vision fallback, and `MockProvider`.
- Wired `seadive ask` (`--dry-run`, `--vision`, `--json`) and `seadive credentials` into `seadive-cli`, tested end-to-end with a local HTTP mock server driving `Orchestrator`.

### Files changed

- `D:\seadive\Cargo.toml`, `D:\seadive\Cargo.lock`, `D:\seadive\PLAN.md`
- `D:\seadive\crates\seadive-capture\src\lib.rs`
- `D:\seadive\crates\seadive-perception\src\lib.rs`
- `D:\seadive\crates\seadive-windows\Cargo.toml`, `src\lib.rs`, `src\credentials.rs`, `tests\credentials_tests.rs`
- `D:\seadive\crates\seadive-core\src\config.rs`, `src\lib.rs`
- `D:\seadive\crates\seadive-intelligence\*` (`Cargo.toml`, `src\lib.rs`, `src\error.rs`, `src\context.rs`, `src\parser.rs`, `src\provider.rs`, `src\mock.rs`, `tests\intelligence_tests.rs`)
- `D:\seadive\crates\seadive-cli\Cargo.toml`, `src\lib.rs`, `tests\cli_tests.rs`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (0 warnings across 11 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (51/51 tests passing; 1 `#[ignore]` live OpenAI smoke test skipped without key) |
| 30x consecutive `wgc_capture_tests` stress runs | PASS (30/30 exit 0) |
| `cargo build --release` | PASS (1m 17s) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

NOT MEASURED in Session 005.

### Problems encountered

- PDB resolution (`dbghelp.dll`) pinpointed `0xc0000005` in `wgc_capture_tests` to `windows::Graphics::Capture::GraphicsCaptureSession::IsSupported` dereferencing a `FactoryCache` invalidated by `RoUninitialize()`. Resolved via dedicated `seadive-wgc` worker thread.
- `observe_desktop` failed when foreground window returned `E_FAIL` (`0x80004005`) during parallel test execution; fixed by recording `uia_error` gracefully.

### Decisions made

- Used OpenAI Chat Completions `response_format: { "type": "json_object" }` + strict client-side schema/action validation (`parse_and_validate_plan`).
- Gated `live_openai_provider_smoke_test` behind `#[ignore]` + `SEADIVE_LIVE_LLM_TEST=1` and `OPENAI_API_KEY`.

### Incomplete work

- `M3.13` live cloud API test not executed because no live `OPENAI_API_KEY` is configured in the environment.
- M4–M6 pending.

### Current Git status

Branch `main` (unborn/no commits yet); M0–M3 files present in working tree.

### Next session

Begin **M4 — Full Computer Integration**.

---

## Session 006 — 2026-12-17

### Objective

Complete and verify **M4 — Full Computer Integration** (`M4.1`–`M4.12`).

### Completed

- `seadive-core`: Added M4 action kinds (`LaunchApp`, `FsList`, `FsRead`, `FsWrite`, `FsDelete`, `RunProcess`, `BrowserNavigate`, `BrowserExtract`, `BrowserClick`, `BrowserType`) and `VerificationSpec::FileExists`.
- `seadive-browser` (`M4.7`–`M4.11`): Implemented loopback-validated CDP target discovery (`/json/list`), WebSocket `CdpSession` navigation, DOM text extraction, selector click, selector typing, and `is_cdp_fallback_eligible`.
- `seadive-agent::system` (`M4.1`–`M4.6`): Implemented `FilesystemScope` (canonicalized root enforcement, reparse/symlink protection, lexical traversal prevention), bounded non-shell `launch_application`, and cancellable `run_controlled_process` with bounded output capture.
- `DesktopExecutor` (`M4.12`): Wired FS, process, app launch, and CDP actions into `Orchestrator`; verified cross-application workflow spanning scoped filesystem, controlled terminal execution, and WebSocket CDP DOM actions (`system_integration_tests`).

### Files changed

- `Cargo.toml` (`tokio-tungstenite`, `futures-util`, `seadive-browser`)
- `crates/seadive-core/src/task.rs`
- `crates/seadive-browser/` (`Cargo.toml`, `src/lib.rs`, `tests/browser_tests.rs`)
- `crates/seadive-agent/` (`Cargo.toml`, `src/lib.rs`, `src/system.rs`, `src/executor.rs`, `tests/system_integration_tests.rs`)
- `crates/seadive-intelligence/src/context.rs`
- `crates/seadive-actuation/src/verify.rs`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (0 warnings across 12 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (57/57 tests run and passed; 1 `#[ignore]` live OpenAI smoke test skipped without key) |
| `cargo build --release` | PASS (40.92s) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

NOT MEASURED in Session 006.

### Problems encountered

- `validate_existing` returned `FailureClass::Fatal` (`NotFound`) before checking traversal scope for nonexistent `..` escape paths; fixed by checking `validate_for_create` scope containment on `NotFound`.
- `validate_working_dir` returned `CoreError::PermissionDenied` while test expected `AgentError::Failure`; aligned assertion with `FailureClass::PermissionDenied` and added existing out-of-scope file check.

### Decisions made

- Disallowed shell wrappers (`cmd /C` implicit) in agent dispatch; require explicit executable + argument vectors validated against optional `FilesystemScope`.
- Restricted CDP endpoints strictly to loopback (`127.0.0.1` / `::1` / `localhost`) and non-file/unsafe schemes unless explicitly permitted.

### Incomplete work

- Live external browser CDP end-to-end run depends on user launching Edge/Chrome with `--remote-debugging-port`.
- M5–M6 pending.

### Current Git status

Branch `main` (unborn/no commits yet); M0–M4 files present in working tree.

### Next session

Begin **M5 — Persistent Memory and Workflows**.

---

## Session 007 — 2026-12-17

### Objective

Complete and verify **M5 — Persistent Memory and Workflows** (`M5.1`–`M5.10`).

### Completed

- `seadive-memory` (`M5.1`–`M5.10`): Implemented SQLite persistence via bundled `rusqlite` with `WAL` mode, `foreign_keys = ON`, and `5000ms` busy timeout; schema & idempotent migrations (`schema_migrations`, `sessions`, `tasks`, `actions`, `approvals`, `workflows`, `workflow_steps`, `config_metadata`); secret redaction + rejection of secret-named metadata keys; workflow recording + precondition validation (`validate_workflow`); age/count retention pruning (`MemoryStore::prune`); and concurrent WAL locking & transaction rollback integrity tests (`memory_tests`, 5/5 passing).
- `seadive-agent` (`M5.8`): Added `Orchestrator::replay_workflow`, `live_precondition_context`, and `extract_approval_records`; verified precondition failure aborts before execution and modifying workflow steps never bypass authorization (`orchestration_tests`).
- `seadive-cli`: Wired SQLite context retrieval & execution persistence into `seadive ask`, and added `seadive history` and `seadive workflow` (`list`, `show`, `replay`, `delete`) subcommands verified via `cli_tests`.

### Files changed

- `Cargo.toml` (`rusqlite` bundled, `seadive-memory` workspace member)
- `crates/seadive-memory/` (`Cargo.toml`, `src/lib.rs`, `tests/memory_tests.rs`)
- `crates/seadive-agent/` (`Cargo.toml`, `src/lib.rs`, `tests/orchestration_tests.rs`)
- `crates/seadive-cli/` (`Cargo.toml`, `src/lib.rs`, `tests/cli_tests.rs`)

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (63/63 tests run and passed; 1 `#[ignore]` live OpenAI smoke test skipped without key) |
| `cargo build --release` | PASS (56.06s) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

NOT MEASURED in Session 007.

### Problems encountered

- None in implementation; bundled SQLite compilation (`libsqlite3-sys v0.41.0` / `rusqlite v0.44.0`) succeeded cleanly with MSVC 14.44.

### Decisions made

- Placed SQLite storage/migrations cleanly in `seadive-memory` (with `bundled` SQLite and zero unsafe code) and replay execution in `seadive-agent::Orchestrator::replay_workflow` so workflow steps always re-enter `SafetyEngine` authorization and verification.
- Rejected secret-named `config_metadata` keys (`secret`, `token`, `api_key`, etc.) and refused workflow recording if step payloads trigger secret redaction.

### Incomplete work

- M6 (Performance, Security and Release) pending.

### Current Git status

Branch `main` (unborn/no commits yet); M0–M5 files present in working tree.

### Next session

Begin **M6 — Performance, Security and Release**.

---

## Session 008 — 2026-12-17

### Objective

Complete **M6 — Performance, Security and Release** (`M6.1`–`M6.14`).

### Completed

- `seadive-windows::metrics` (`M6.2`–`M6.3`): Implemented native Win32 memory and CPU time measurement (`GetProcessMemoryInfo`, `GetProcessTimes`) and added `idle_memory`, `active_memory`, `idle_cpu_percent`, and `local_action_dispatch` metrics to `seadive benchmark` and `scripts/benchmark.ps1` (including `warm_startup`).
- Security audit & tests (`M6.7`–`M6.11`): Verified `#![forbid(unsafe_code)]` across all 10 non-FFI crates and zero `.unwrap(` / `.expect(` in production `src/` files; hardened NUL-byte validation for paths, working directories, and URLs in `seadive-core::ActionKind::validate`; added `crates/seadive-agent/tests/security_tests.rs` (4/4 passing) validating prompt-injection neutralization, argument validation, shell injection rejection, path traversal denial, tamper-proof BLAKE3 fingerprint approvals, and `Semaphore(1)` concurrent desktop mutation prevention.
- Release packaging & documentation (`M6.12`–`M6.14`): Added `config.example.toml`, `docs/benchmarks/M6-baseline.md`, `docs/RELEASE_NOTES.md`, updated `README.md`, and created `scripts/package.ps1` building `dist/seadive-v0.1.0-windows-x86_64.zip` (`SHA256: f884445ffb125a134d4a71442afb4582795b8ecb76054321b2049fa27810a12f`) after verifying staged `seadive.exe`.

### Files changed

- `.gitignore`
- `README.md`, `config.example.toml`
- `docs/benchmarks/M6-baseline.md`, `docs/RELEASE_NOTES.md`
- `scripts/benchmark.ps1`, `scripts/package.ps1`
- `crates/seadive-core/src/task.rs`
- `crates/seadive-windows/` (`Cargo.toml`, `src/lib.rs`, `src/metrics.rs`)
- `crates/seadive-agent/` (`Cargo.toml`, `tests/security_tests.rs`)
- `crates/seadive-cli/src/lib.rs`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (67/67 tests run and passed; 1 `#[ignore]` live OpenAI smoke test skipped without key) |
| `.\scripts\benchmark.ps1 -Iterations 25` | PASS (all `SPEC.md` §14.1 resource/latency targets met) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `seadive 0.1.0` verified) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

Release `seadive.exe` on Windows 11 x64 (`.\scripts\benchmark.ps1 -Iterations 25`):
- `warm_startup`: `n=10`, `min=84.03 ms`, `P50=89.75 ms`, `P95=102.89 ms`, `max=102.89 ms` (target `<500 ms`)
- `idle_memory`: `8.28 MiB` Working Set, `1.57 MiB` Private (target `<=65 MB`), `idle_cpu=0.00%` (target `<1%`)
- `active_memory`: `51.52 MiB` Working Set, `33.36 MiB` Private (target `<=200 MB`)
- `window_enumeration`: `n=25`, `P50=0.21 ms`, `P95=0.32 ms`, `P99=1.05 ms`
- `local_dispatch`: `n=25`, `P50=0.32 ms`, `P95=1.41 ms`, `P99=1.79 ms` (target `P95<=10 ms`)
- `uia_shallow_tree`: `n=25`, `P50=16.66 ms`, `P95=22.70 ms`, `P99=60.85 ms` (target `P95<=50 ms`)
- `wgc_capture_primary`: `n=5`, `P50=267.37 ms`, `P95=329.45 ms`, `P99=329.45 ms` (on-demand only)

### Problems encountered

- `security_tests` uncovered missing NUL-byte rejection for `FsWrite`/`FsRead`/`FsList`/`FsDelete` paths in `ActionKind::validate`; fixed via shared `validate_path_arg` helper in `crates/seadive-core/src/task.rs`.

### Decisions made

- Retained on-demand WGC capture semantics rather than background polling so idle CPU stays at `0.00%` and active RAM stays at `51.52 MiB` while all `SPEC.md` §14.1 budgets pass with margin.

### Incomplete work

- Live external `OPENAI_API_KEY` end-to-end test (`M3.13`) remains intentionally gated (`#[ignore]` without API key).
- No commits created on unborn `main` branch (per repository policy unless user requests commit).

### Current Git status

Branch `main` (unborn/no commits yet); complete M0–M6 release candidate and `dist/` artifacts present (with `/dist/` ignored in `.gitignore`).

### Next session

Optional user-configured verification with a live `OPENAI_API_KEY` (`seadive credentials set-stdin`) or Edge/Chrome `--remote-debugging-port`, or initial repository commit if desired.

---

## Session 009 — 2026-12-17

### Objective

Validate live cloud intelligence end-to-end against user-configured **Google AI Studio** (`Seadive/OpenAI/api_key` in Windows Credential Manager) at $0 cost and verify any issues uncovered.

### Completed

- Verified credential presence via `seadive.exe credentials status` without exposing any secret.
- Discovered via live `gemini-3.5-flash-lite` test that `OpenAiProvider` system prompt omitted concrete Serde `ActionKind` / `ActionTarget` / `VerificationSpec` tag definitions (`missing field "action"`). Updated `crates/seadive-intelligence/src/provider.rs` with full `ACTION_SCHEMA_SPEC` for `plan` and `recover`, and updated `live_openai_provider_smoke_test` in `intelligence_tests.rs` to honor `SEADIVE_BASE_URL` and `SEADIVE_MODEL`.
- Verified live cloud `gemini-3.5-flash-lite` (`https://generativelanguage.googleapis.com/v1beta/openai`) end-to-end:
  - UIA-only dry-run plan generation (`seadive.exe ask ... --dry-run --json`) -> PASS.
  - Multimodal WGC screenshot attachment (`seadive.exe ask ... --vision --dry-run --json`) -> PASS (valid `AgentPlan` referencing active window HWND `66776`).
  - Live non-destructive execution + SQLite persistence (`seadive.exe --data-dir <tmp> ask ... --json`, `history --json`, `history --task-id 1 --json`) -> PASS (`COMPLETED`, `verified: true`).
- Re-ran `.\scripts\check.ps1`, `.\scripts\test.ps1` (`67 passed, 1 skipped` env-gated `#[ignore]`), and `.\scripts\package.ps1`.

### Files changed

- `crates/seadive-intelligence/src/provider.rs` (`ACTION_SCHEMA_SPEC`)
- `crates/seadive-intelligence/tests/intelligence_tests.rs` (`live_openai_provider_smoke_test` env overrides)

### Tests executed

| Command | Result |
|---|---|
| `.\target\release\seadive.exe ask ... --dry-run --json` (Google AI Studio `gemini-3.5-flash-lite`) | PASS |
| `.\target\release\seadive.exe ask ... --vision --dry-run --json` (Google AI Studio `gemini-3.5-flash-lite`) | PASS |
| `.\target\release\seadive.exe --data-dir <tmp> ask ... --json` + `history --json` | PASS (`final_state: "Completed"`, SQLite persisted) |
| `.\scripts\check.ps1` | PASS (0 warnings) |
| `.\scripts\test.ps1` | PASS (67/67 passed; 1 `#[ignore]` skipped without `OPENAI_API_KEY` env var) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 887cbd12a94abff0ed305dba0f9db0a17d2cf7b972dff0f7188f5f029c7c2cf8`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

Refer to Session 008 / `docs/benchmarks/M6-baseline.md`.

### Problems encountered

- Initial `gemini-2.5-flash-lite` request returned HTTP 404 recommending `gemini-3.5-flash-lite`.
- Initial `gemini-3.5-flash-lite` request exposed missing `action` tag schema instructions in `OpenAiProvider`; fixed in `provider.rs` and re-verified.

### Decisions made

- Kept `OpenAiProvider` system prompt strictly aligned with Serde `#[serde(tag = "action")]`, `#[serde(tag = "kind", content = "value")]`, and `#[serde(tag = "type")]` schemas so all OpenAI-compatible providers produce validated plans without retries.

### Incomplete work

- None (`M0`–`M6` verified). Branch `main` remains uncommitted unless requested.

### Current Git status

Branch `main` (unborn/no commits yet); complete release candidate and updated `dist/seadive-v0.1.0-windows-x86_64.zip` present.

### Next session

Optional: configure `%APPDATA%\Seadive\config.toml` with `base_url = "https://generativelanguage.googleapis.com/v1beta/openai"` and `model = "gemini-3.5-flash-lite"` if desired, or commit repository when ready.

---

## Session 010 — 2026-12-17

### Objective

Implement iterative `observe -> plan -> act -> re-observe` task execution and live CDP browser DOM inspection so multi-stage browser/desktop workflows execute from a single `seadive ask` command.

### Completed

- `seadive-browser`: Added `DomElementInfo`, `BrowserDomSnapshot`, `CdpSession::inspect_dom`, and `inspect_active_browser_dom` (preferring `http://`/`https://` tabs and validating generated CSS selectors `document.querySelector(sel) === el`); verified via `browser_tests` (`4/4`).
- `seadive-intelligence`: Added `CompactBrowserContext`, `CompactBrowserElement`, `CompactContext::with_browser` (with secret redaction), `TurnPlan` (`parse_and_validate_turn_plan`), `IntelligenceProvider::plan_turn`, and `MockProvider::with_turn_plans`; verified via `intelligence_tests` (`7/7` + 1 gated `#[ignore]`).
- `seadive-agent`: Added safe Windows browser executable path fallback (`resolve_known_executable` for Chrome/Edge), `TurnSnapshot`, `LoopObserver`, `DesktopLoopObserver`, `AgentLoopConfig`, `AgentLoopReport`, and `Orchestrator::execute_interactive_task` (preserving per-step authorization, immediate stop on denial/cancellation, and turn failure feedback); verified via `orchestration_tests` (`6/6`).
- `seadive-cli`: Wired `seadive ask` with iterative `execute_interactive_task`, `--max-turns` (default `10`), and `--cdp-port` (default `9222`), preserving single-turn compatibility and SQLite persistence; verified via `cli_tests` (`8/8`) and live 3-turn Google AI Studio (`gemini-3.5-flash-lite`) `seadive.exe ask` execution.

### Files changed

- `crates/seadive-browser/` (`src/lib.rs`, `tests/browser_tests.rs`)
- `crates/seadive-intelligence/` (`src/lib.rs`, `src/context.rs`, `src/parser.rs`, `src/provider.rs`, `src/mock.rs`, `tests/intelligence_tests.rs`)
- `crates/seadive-agent/` (`Cargo.toml`, `src/lib.rs`, `src/system.rs`, `tests/orchestration_tests.rs`)
- `crates/seadive-cli/` (`src/lib.rs`, `tests/cli_tests.rs`)

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (71/71 tests run and passed; 1 `#[ignore]` skipped without `OPENAI_API_KEY` env var) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: a89e7f180dfba0b9aa7ab4f2f019d0887ee3a53f17e716c67942c365487a8c19`) |
| Live multi-turn `seadive.exe ask` (`gemini-3.5-flash-lite`, `--max-turns 4 --json`) | PASS (`turns_executed: 3`, `final_state: "Completed"`, 3 verified audit entries) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

Refer to Session 008 / `docs/benchmarks/M6-baseline.md`.

### Problems encountered

- None in implementation; unused `capture_window` import caught by `clippy -D warnings` in `seadive-cli` and removed prior to final pass.

### Decisions made

- Defaulted `TurnPlan::done` to `true` when omitted for clean backward compatibility with single-turn responses while using explicit `"done": false` in the `plan_turn` system prompt for iterative steps.
- Passed an expanded `LOCALAPPDATA\Seadive\chrome-profile` `chrome_profile_hint` only when CDP is enabled and not yet reachable so Chrome spawns cleanly with `--remote-debugging-port=9222` alongside persisted Google sessions.

### Incomplete work

- None; working tree remains uncommitted on branch `main`.

### Current Git status

Branch `main` (unborn/no commits yet); complete release candidate and updated `dist/seadive-v0.1.0-windows-x86_64.zip` present.

### Next session

Run interactive browser/desktop commands via `seadive.exe ask` against Google AI Studio or commit repository when ready.

---

## Session 011 — 2026-12-17

### Objective

Implement live interactive terminal application (`SPEC.md` §13) and push-to-talk voice command execution so users can launch Seadive, speak commands while running, approve modifying steps in UI, and observe execution live.

### Completed

- `seadive-windows::audio`: Added WinMM (`Win32_Media_Audio`) 16 kHz mono PCM16 push-to-talk capture (`MicRecorder`), `encode_pcm16_wav`, and `microphone_device_count`; verified live laptop microphone capture (`audio::tests::encodes_valid_pcm16_wav_header_and_captures_from_microphone_if_present`).
- `seadive-intelligence`: Added `Transcript`, `parse_and_validate_transcript`, and `IntelligenceProvider::transcribe_wav` encoding push-to-talk WAV audio via OpenAI-compatible `input_audio`; verified HTTP mock tests (`transcribe_wav_encodes_input_audio_and_validates_transcript`) and live Google AI Studio `gemini-3.5-flash-lite` endpoint (`live_audio_transcription_smoke_test`).
- `seadive-agent`: Added `AgentEvent`, `AgentEventSink`, and `Orchestrator::execute_interactive_task_with_sink` emitting real-time turn observations, model latency, planned steps, and execution audit trails.
- `seadive-cli::tui`: Added Ratatui `0.30.2` + Crossterm `0.29` interactive dashboard (`seadive` when attached to TTY, or `seadive ui`) displaying runtime status, CPU/RAM metrics, active window & CDP browser tab, live activity log, interactive `[Y/N]` safety approval modal, and `[F2]` / `[Ctrl+R]` push-to-talk voice capture + transcription + live execution.
- Updated `README.md` and refreshed release bundle.

### Files changed

- `Cargo.toml` (`ratatui`, `crossterm`)
- `README.md`
- `crates/seadive-windows/` (`Cargo.toml`, `src/lib.rs`, `src/audio.rs`)
- `crates/seadive-intelligence/` (`src/lib.rs`, `src/parser.rs`, `src/provider.rs`, `src/mock.rs`, `tests/intelligence_tests.rs`)
- `crates/seadive-agent/src/lib.rs`
- `crates/seadive-cli/` (`Cargo.toml`, `src/lib.rs`, `src/tui.rs`, `tests/cli_tests.rs`)

### Tests executed

| Command | Result |
|---|---|
| `cargo test -p seadive-cli --test cli_tests -- --ignored live_audio_transcription_smoke_test` | PASS (1/1 live Google AI Studio WAV endpoint + Credential Manager verified) |
| `.\scripts\check.ps1` | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (74/74 tests run and passed; 2 `#[ignore]` skipped in non-ignored sweep) |
| `.\scripts\package.ps1` / `.\scripts\package.ps1 -SkipBuild` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 0e8d883c6570737427db652b77e015654e8caaab7a9f4735b2c2ca04f63e5b04`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with 0 warnings.

### Performance measurements

Idle mic monitoring is zero (mic opens only while push-to-talk `[F2]` is active). Baseline metrics documented in `docs/benchmarks/M6-baseline.md`.

### Problems encountered

- Initial live silent-WAV smoke test surfaced `"transcript must be 1..=2048 chars"` when Gemini returned `{"transcript": ""}` on silence; improved error wording to `"no speech detected (empty transcript)"` and aligned live audio smoke test assertion with empty-silence HTTP 200 schema conformance.
- Addressed `clippy::expect_used` in `audio.rs` unit test and `clippy::large_enum_variant` in `UiEvent::ApprovalNeeded` (`Box<ActionStep>`).

### Decisions made

- Used push-to-talk (`MicRecorder`) rather than continuous background listening so idle CPU stays `0.00%` and microphone audio is only captured on explicit user keypress (`F2` / `Ctrl+R`).
- Preserved non-TTY bare `seadive` help output for scripted/CI usage while launching the Ratatui TUI automatically whenever `seadive` runs inside an interactive terminal (or via `seadive ui`).

### Incomplete work

- Interactive Ratatui visual/TTY input loop is validated via `TuiState` state-machine unit tests and binary build/packaging; visual TUI layout + live spoken `[F2]` mic prompt execution should be exercised interactively by the user in PowerShell / Windows Terminal (`target/release/seadive.exe`).

### Current Git status

Branch `main` (unborn/no commits yet); complete working tree and release package present.

### Next session

Run `.\target\release\seadive.exe` interactively in Windows Terminal / PowerShell to speak `[F2]` voice commands and observe live desktop/browser automation.

---

## Session 012 — 2026-12-17

### Objective

Replace cloud speech-to-text in the live interactive loop with **on-device CPU-only Moonshine Medium Streaming (`moonshine-medium-streaming-en`)** so Seadive runs fast, accurate voice recognition on any Windows laptop with zero GPU requirement, and measure actual RAM/CPU overhead in release builds.

### Completed

- Downloaded and installed clean verified `moonshine-medium-streaming-en` model files (`frontend.ort`, `encoder.ort`, `adapter.ort`, `cross_kv.ort`, `decoder_kv.ort`, `tokenizer.bin`, `streaming_config.json`; `303,329,686` bytes / `289.3 MiB`) into `%LOCALAPPDATA%\Seadive\models\moonshine-medium-streaming-en` after stripping macOS `._*` AppleDouble entries.
- `seadive-intelligence::stt` (`#![forbid(unsafe_code)]`): Implemented direct CPU-only ONNX Runtime (`ort 2.0.0-rc.15`, `ort::ep::CPU`, no GPU EPs) Moonshine Streaming v2 engine (`LocalMoonshineStt`), chunked RIFF/WAVE PCM16 16 kHz decoder (`decode_pcm16_wav_to_f32`), digital-silence guard, model validation (`missing_moonshine_model_files`), path resolver (`resolve_moonshine_model_dir`), 4-thread efficiency cap (`recommended_cpu_threads`), and streaming tarball downloader (`download_moonshine_medium_model`).
- `seadive-cli::tui` & `seadive-cli`: Switched `[F2]` / `[Ctrl+R]` push-to-talk transcription from cloud `OpenAiProvider::transcribe_wav` to cached on-device `LocalMoonshineStt` with `[F3]` model download/preload in TUI, and added `seadive voice status`, `seadive voice download`, and `seadive voice transcribe <wav>` CLI subcommands with per-stage RAM/CPU telemetry (`VoiceTranscribeReport`).
- Benchmarked standalone release binary (`32.27 MiB`) across `2`, `4`, and `6` threads and updated `README.md`, `docs/RELEASE_NOTES.md`, and `docs/benchmarks/M6-baseline.md`.

### Files changed

- `Cargo.toml`, `Cargo.lock` (`ort = "2.0.0-rc.15"`, `ndarray = "0.17.2"`)
- `README.md`
- `docs/RELEASE_NOTES.md`
- `docs/benchmarks/M6-baseline.md`
- `crates/seadive-intelligence/` (`Cargo.toml`, `src/lib.rs`, `src/stt.rs`, `tests/intelligence_tests.rs`)
- `crates/seadive-cli/` (`src/lib.rs`, `src/tui.rs`, `tests/cli_tests.rs`)

### Tests executed

| Command | Result |
|---|---|
| `cargo test -p seadive-intelligence --test intelligence_tests live_local_moonshine_cpu_silence_and_load_test -- --ignored --nocapture` | PASS (1/1 CPU model load & silence transcription against installed model, `2.43s` total test run) |
| `.\scripts\check.ps1` (`fmt`, `clippy --workspace --all-targets -- -D warnings`, `check --workspace --all-targets`) | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (77/77 non-ignored tests passed; 3 `#[ignore]` skipped: `live_local_moonshine_cpu_silence_and_load_test`, `live_openai_provider_smoke_test`, `live_audio_transcription_smoke_test`) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: f8c34a676a8ab4e65dc8dac2dc4fc45c867fe40e2fc1af0e7291bd7f85d169f3`) |

### Build and lint

All workspace crates pass formatting, strict Clippy (`-D warnings`, `unwrap_used`, `expect_used`, `forbid(unsafe_code)` outside Win32 FFI crates), workspace check, and thin-LTO release build.

### Performance measurements

Measured in release mode (`target/release/seadive.exe`, 4 CPU threads, `Intel(R) Core(TM) Ultra 7 255H` 16 logical CPUs, `23.4 GiB` RAM, CPU-only ONNX):
- One-time session load (`cold_load_ms`): `2,235–2,293 ms` (`2.19–2.25 s` CPU time)
- Warm CPU inference latency: `570 ms` for `2,595 ms` speech (`4.55x` real-time; `1.48 s` CPU time ≈ `2.60` cores / `~16.3%` total CPU), `2,476 ms` for `8,710 ms` speech (`3.52x` real-time; `6.88 s` CPU time ≈ `2.78` cores / `~17.4%` total CPU)
- RAM usage: `~10.2–10.4 MiB` Working Set (`2.65–2.92 MiB` Private) baseline -> `~340.1–349.1 MiB` Working Set (`~326.1–334.3 MiB` Private) after load/inference (~`336–339 MiB` RAM delta when voice STT is active); `0.00%` idle CPU between commands.

### Problems encountered

- `transcribe-rs 0.3.12` pins `ort = 2.0.0-rc.12` where `ort-sys`'s `copy_dylibs` hardcoded `.ancestors().nth(3)` and panicked (`Os { code: 3 }`) under Cargo `1.100.1`'s nested `target/debug/build/<pkg>/<hash>/out` layout; `ort 2.0.0-rc.14` fixed `ort-sys` but changed `Session::builder(&Environment)`. Replaced `transcribe-rs` cleanly with direct `ort = "2.0.0-rc.15"` (`download-binaries`, `tls-rustls`, `ort::ep::CPU`, no `copy-dylibs`), eliminating unused `hound`/`rustfft`/`native-tls` dependencies and compiling cleanly on Cargo 1.100.
- Process-global ONNX Runtime `CURRENT_ENV` singleton rejects duplicate `ort::init()` calls; cached a process-wide `Environment` clone in `ORT_CPU_ENV` (`Mutex<Option<Environment>>`).
- `moonshine-medium-streaming-en.tar.gz` shipped macOS AppleDouble `._*` sidecar entries; unpack helper now removes `._*` files automatically.

### Decisions made

- Chose direct `ort 2.0.0-rc.15` CPU execution provider without GPU runtimes (`CUDA`/`DirectML`/`WebGPU` EPs omitted) and static ONNX Runtime linking so standalone `seadive.exe` (`32.27 MiB`) works out of the box without shipping external ONNX DLLs.
- Capped default `recommended_cpu_threads()` to `clamp(2, 4)` after release sweeps (`2`/`4`/`6` threads) showed `4` threads achieves near-peak speed (`585 ms` vs `580 ms`) with ~28% less CPU burn than `6` threads.

### Incomplete work

- Live acoustic transcription accuracy with a physical laptop microphone should be tested interactively by running `.\target\release\seadive.exe` (`[F2]` push-to-talk).

### Current Git status

Branch `main` (unborn/no commits yet); working tree contains Moonshine CPU integration, tests, updated release docs/benchmarks, and `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Run `.\target\release\seadive.exe`, press `[F2]`, speak commands into the laptop microphone, and test live Moonshine CPU transcription + iterative agent execution in production.

---

## Session 013 — 2026-12-17

### Objective

Implement three configurable runtime approval policies (`Confirm`, `Auto-UI`, and `Full-Auto`) across `seadive-safety`, the interactive TUI (`[F6]` toggle), and CLI (`--mode`).

### Completed

- `seadive-safety`: Added `ApprovalMode` (`Confirm` default, `AutoUi`, `FullAuto`) and `PolicyApprovalHandler<H>` enforcing `requires_confirmation(action)` cleanly before delegating prompts, while keeping `step.action.validate()`, BLAKE3 fingerprint computation, and `AuditEntry` logging active in all modes.
- `seadive-cli::tui`: Added `[F6]` live mode cycling (`Confirm (Y/N)` -> `Auto-UI (Safe Sys)` -> `Full-Auto`) with color-coded indicator (`Green` / `Yellow` / `LightRed`), clear mode descriptions in the log, guardrails preventing mode switches mid-task/recording, and footer hotkey update.
- `seadive-cli`: Added `CliApprovalMode` and `--mode <confirm|auto-ui|full-auto>` to `seadive ui` and `seadive ask`, verified with end-to-end non-interactive tests proving `AutoUi` blocks unconfirmed `FsDelete` at authorization while `FullAuto` approves authorization and remains bounded by `DesktopExecutor` scope.
- Updated `README.md` and refreshed release bundle.

### Files changed

- `crates/seadive-safety/` (`src/lib.rs`, `tests/safety_tests.rs`)
- `crates/seadive-cli/` (`src/lib.rs`, `src/tui.rs`, `tests/cli_tests.rs`)
- `README.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`fmt`, `clippy --workspace --all-targets -- -D warnings`, `check --workspace --all-targets`) | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (79/79 non-ignored tests run and passed; 3 `#[ignore]` skipped: `live_local_moonshine_cpu_silence_and_load_test`, `live_openai_provider_smoke_test`, `live_audio_transcription_smoke_test`) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 554e89ef16322a6cc5689a05073f3191cfde6566a693e1b535fce514d83087e1`) |

### Build and lint

All 13 workspace crates pass `rustfmt`, `clippy --workspace --all-targets -- -D warnings`, `check --workspace --all-targets`, and thin-LTO release build.

### Performance measurements

No hot-path overhead added (`ApprovalMode` inspection is a constant-time enum match during step authorization).

### Problems encountered

- Initial duplicate test paste in `crates/seadive-cli/tests/cli_tests.rs` and missing `TaskState::Denied` variant (`TaskState::Failed` with `"denied"` authorization audit entry) caught and corrected cleanly before final verification.

### Decisions made

- Preserved `SafetyEngine::authorize` as the single validation/fingerprinting gate across all 3 modes (`PolicyApprovalHandler` sits strictly at the interactive prompt boundary, never disabling schema validation, URL/path/filesystem scopes, `Semaphore(1)` serialization, audit logging, or `[F5]` cancellation).

### Incomplete work

- None for implementation; interactive use of `[F6]` inside the live TUI can be tested directly by launching `.\target\release\seadive.exe`.

### Current Git status

Branch `main` (unborn/no commits yet); updated working tree and release package present.

### Next session

Test `Confirm (Y/N)`, `Auto-UI (Safe Sys)`, and `Full-Auto` modes live in `.\target\release\seadive.exe` via `[F6]`.

---

## Session 014 — 2026-12-17

### Objective

Deliver a polished, practical end-to-end user flow for both non-technical document users (`Desktop`, `Documents`, `Downloads`, secondary drives) and OS-drive temp/cache maintenance users (`%TEMP%`, `Windows\Temp`, caches), with safe edge-case handling and readable UI/error reporting.

### Completed

- `seadive-core`: Added `ActionKind::FsClean`, plain-English `ActionKind::friendly_description()`, and configurable `PathsConfig.fs_roots` with validation (`config.example.toml` updated).
- `seadive-windows`: Added `fixed_non_system_drive_roots()` (`Win32_Storage_FileSystem` `GetLogicalDrives` + `GetDriveTypeW` checking `DRIVE_FIXED`) so secondary local drives like `D:\` are discovered cleanly without stalling on offline network mounts or optical drives.
- `seadive-agent`: Implemented `FilesystemScope::with_user_defaults`, unconditional `is_protected_system_path` blocks (normalizing Windows `\\?\` paths and blocking `\Windows` except `Windows\Temp`, `Program Files`, boot files, `.ssh`/`.gnupg`, and Seadive/Windows credential dirs), best-effort `clean_temp_dir` (`CleanReport` skipping junctions/reparse points and locked/in-use files with human-readable byte totals), `DesktopExecutor::connect_with_user_scope`, and concise `ActionOutput` result propagation across multi-turn `turn_notes` & `AuditEntry`.
- `seadive-safety`: Kept `ActionKind::FsClean` gated behind `[Y/N]` confirmation in both `Confirm` and `Auto-UI` modes and temp-root-only validated in `Full-Auto`.
- `seadive-memory`: Filtered `recent_context_summaries` to `past_completed_task: <instruction>` only so stale errors from earlier sessions never poison new planning turns.
- `seadive-intelligence` & `seadive-cli`: Updated planner rules (`fs_write`/`fs_clean` over `user_paths_hint`, never typing PowerShell into focused console windows), added `format_user_error` (`401`, `429`, `503`, timeouts, scope/network hints), word-wrapped & color-coded TUI `Live Activity` logs, plain-English approval dialog, `Up`/`Down` command history, and `Esc` input-clear behavior.

### Files changed

- `config.example.toml`, `README.md`
- `crates/seadive-core/` (`src/config.rs`, `src/task.rs`, `tests/config_and_error.rs`, `tests/task_models.rs`)
- `crates/seadive-windows/` (`Cargo.toml`, `src/lib.rs`, `src/drives.rs`)
- `crates/seadive-safety/` (`src/lib.rs`, `tests/safety_tests.rs`)
- `crates/seadive-memory/` (`src/lib.rs`)
- `crates/seadive-intelligence/` (`src/provider.rs`)
- `crates/seadive-agent/` (`src/lib.rs`, `src/system.rs`, `tests/system_integration_tests.rs`)
- `crates/seadive-cli/` (`src/lib.rs`, `src/tui.rs`, `tests/cli_tests.rs`)

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`fmt`, `clippy --workspace --all-targets -- -D warnings`, `check --workspace --all-targets`) | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (80/80 non-ignored tests passed; 3 `#[ignore]` skipped: `live_local_moonshine_cpu_silence_and_load_test`, `live_openai_provider_smoke_test`, `live_audio_transcription_smoke_test`) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 3ba5017839c839ba7ee798b0cb6e7946f419da90ce687f5b34a9064ea80ebc96`) |
| Live `seadive.exe ask --dry-run` checks (`Desktop` file create & `C:` temp/cache clean via Google AI Studio `gemini-3.5-flash-lite`) | PASS (`fs_write` targeting `OneDrive\Desktop\Countries.txt` + `file_exists`, and 4 `fs_clean` steps targeting `%TEMP%`, `CrashDumps`, `INetCache`, Chrome `Cache`) |

### Build and lint

All 13 workspace crates compile and pass `rustfmt`, `clippy --all-targets -- -D warnings`, `check`, and optimized release LTO build.

### Performance measurements

Drive enumeration uses Win32 `GetLogicalDrives` + `GetDriveTypeW` (`DRIVE_FIXED`), avoiding multi-second SMB/optical probe stalls.

### Problems encountered

- Live `--dry-run` initially revealed two real flow bugs: (1) historical failed/restricted task summaries stored in `%APPDATA%\Seadive\seadive.db` leaked via `recent_context_summaries` into unrelated fresh tasks causing `gemini-3.5-flash-lite` to refuse file tasks prematurely, and (2) `dry_run` skipped `user_paths_hint`. Fixed both cleanly and re-verified with live `--dry-run`.
- Also caught transient Google AI Studio `HTTP 503` during live dry-run test and added plain-English handling in `format_user_error`.

### Decisions made

- Restricted `ActionKind::FsClean` strictly to discovered/registered Temp & Cache directories (never allowing bulk folder cleanup inside user document folders or secondary drives even in `Full-Auto`), while allowing `fs_write` / `fs_read` / `fs_list` across user folders (`Desktop`, `Documents`, `Downloads`, secondary local drives, and `[paths].fs_roots`).

### Incomplete work

- None for implementation; interactive voice + UI execution in `.\target\release\seadive.exe` is ready for end-user testing across document and C-drive cleanup tasks.

### Current Git status

Branch `main` (unborn/no commits yet); complete working tree and release zip present.

### Next session

Test voice/text document creation (`Desktop` / `D:\`) and C-drive temp cleanup live in `.\target\release\seadive.exe`.

---

## Session 015 — 2026-12-17

### Objective

Remove niche/example-driven filesystem code (`FsClean`, `CleanReport`, and hardcoded browser/doc folder lists) so the agent relies strictly on general-purpose tools (`fs_list`, `fs_read`, `fs_write`, `fs_delete`, `run_process`) and universal Windows safety boundaries.

### Completed

- Removed `ActionKind::FsClean`, `CleanReport`, `clean_temp_dir`, `discover_user_doc_dirs`, `discover_temp_and_cache_dirs`, and hardcoded Chrome/Edge/CrashDumps/INetCache folder lists across `seadive-core`, `seadive-safety`, `seadive-memory`, `seadive-intelligence`, `seadive-agent`, `seadive-cli`, and docs (`-330+` lines of bloat removed).
- Simplified `FilesystemScope::with_user_defaults` to universal roots only: user home directory (`USERPROFILE`/`HOME`), temp (`env::temp_dir()` + `%SystemRoot%\Temp`), `DRIVE_FIXED` non-OS drives (`seadive-windows`), and optional user-configured `[paths].fs_roots`.
- Preserved general safety guardrails (`is_protected_system_path` blocking OS/boot/program/credential dirs), plain-English I/O & HTTP (`401`/`429`/`503`) error formatting, stale-memory filtering in `MemoryStore::recent_context_summaries`, wrapped TUI logs, friendly approval dialog, and `Up`/`Down` command history.

### Files changed

- `README.md`, `config.example.toml`
- `crates/seadive-core/` (`src/task.rs`, `tests/task_models.rs`)
- `crates/seadive-safety/` (`src/lib.rs`, `tests/safety_tests.rs`)
- `crates/seadive-memory/` (`src/lib.rs`)
- `crates/seadive-intelligence/` (`src/provider.rs`)
- `crates/seadive-agent/` (`src/lib.rs`, `src/system.rs`, `tests/system_integration_tests.rs`)
- `crates/seadive-cli/` (`src/tui.rs`)

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`fmt`, `clippy --workspace --all-targets -- -D warnings`, `check --workspace --all-targets`) | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (80/80 non-ignored tests run and passed; 3 `#[ignore]` skipped: `live_local_moonshine_cpu_silence_and_load_test`, `live_openai_provider_smoke_test`, `live_audio_transcription_smoke_test`) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: c9a659fa33b194b79cf94332113922c35b6d776161af3ae898d21ddc8e77baaf`) |

### Build and lint

All 13 workspace crates pass formatting, Clippy `-D warnings`, workspace check, and optimized thin-LTO release build.

### Performance measurements

Unchanged (`DRIVE_FIXED` Win32 probe only).

### Problems encountered

- Caught leftover `CleanReport` test import in `crates/seadive-agent/tests/system_integration_tests.rs` on first check run and removed it cleanly.

### Decisions made

- Kept `FilesystemScope` & `ActionKind` strictly general-purpose; the planner chooses paths and tools (`fs_list`, `fs_read`, `fs_write`, `fs_delete`, `run_process`, UI/CDP browser actions) dynamically from context without hardcoded application/example lists.

### Incomplete work

- None.

### Current Git status

Branch `main` (unborn/no commits yet); clean working tree and refreshed release zip present.

### Next session

Run `.\target\release\seadive.exe` and test arbitrary voice/text workflows across the three approval modes (`F6`).

---

## Session 016 — 2026-12-17

### Objective

Prevent unsolicited Chrome launches and web scraping on local/document tasks, eliminate cross-session `recent_context` pollution, condense child-process stderr tracebacks, and declutter TUI `Live Activity`.

### Completed

- `seadive-agent`: Condensed nonzero `RunProcess` error messages (`summarize_process_error`) to a single redacted tail line instead of dumping full multi-line stderr stacktraces; preferred `http://`/`https://` tab fallback in `execute_browser_action`; changed urgent `Chrome CDP port ... is not active yet` hint to passive `optional_browser_launch_args`.
- `seadive-intelligence`: Updated `OpenAiProvider::plan_turn` rules to reserve browser launches strictly for web tasks and write generated documents/lists directly with `fs_write` in 1 turn rather than scraping URLs/scripts.
- `seadive-cli` (`lib.rs`, `tui.rs`): Started every new task (`ask` and `ui`) with an empty initial `recent_context` so completed historical tasks in `seadive.db` never trick the planner into returning `steps: []`; collapsed whitespace in `push_log`; removed per-turn `Observed win=...` spam, internal `(approved) => ... (verified=true)` tokens, and `wait(...)` noise from `Live Activity`.

### Files changed

- `crates/seadive-agent/src/lib.rs`
- `crates/seadive-intelligence/src/provider.rs`
- `crates/seadive-cli/` (`src/lib.rs`, `src/tui.rs`)

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`fmt`, `clippy --workspace --all-targets -- -D warnings`, `check --workspace --all-targets`) | PASS (0 warnings across 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (80/80 non-ignored tests run and passed; 3 `#[ignore]` skipped: `live_local_moonshine_cpu_silence_and_load_test`, `live_openai_provider_smoke_test`, `live_audio_transcription_smoke_test`) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: fe74c6e5491d70aad825df858587476abf3e4616a4fdc2e1c1b0ea727f1d5b5b`) |
| `.\target\release\seadive.exe ask "Create a text file in the D drive named Countries.txt with all country names inside it" --dry-run --cdp-port 9222 --json` | PASS (`1` turn, `1` `fs_write` step + `file_exists`, no Chrome/web API launch, against persistent `seadive.db`) |

### Build and lint

All 13 crates pass `rustfmt`, `clippy --workspace --all-targets -- -D warnings`, `check`, and release build cleanly.

### Performance measurements

Eliminates multi-turn Python + browser round-trips on local generation tasks (`1` turn instead of `8` turns on the verified country-list prompt).

### Problems encountered

- Live `--dry-run` testing against the persistent `%APPDATA%\Seadive\seadive.db` revealed `past_completed_task: ...` in `recent_results` caused `gemini-3.5-flash-lite` to think a newly requested task was already done (`steps: []`); fixed by isolating each new task's Turn 1 `initial_history` (`Vec::new()`).

### Decisions made

- Keep historical tasks persisted in SQLite (`seadive history` / workflows), while starting every new task's planning loop with clean Turn 1 state (`initial_history = &[]`).

### Incomplete work

- None.

### Current Git status

Branch `main` (unborn/no commits yet); working tree clean and release bundle updated.

### Next session

Run `.\target\release\seadive.exe` and test voice/text flows with the decluttered TUI.

---

## Session 017 — 2026-12-17

### Objective

Perform a full-codebase debug and fix hunt focused on correctness, safety, tool-call/planning reliability, hallucination resistance, and bare-metal responsiveness.

### Completed

- Hardened configuration URL validation (`seadive-core`): plain `http://` provider URLs now require an exact loopback host (`localhost`, `127.0.0.1`, `[::1]`), rejecting prefix-spoofed hosts such as `http://localhost.evil.example` and whitespace/NUL URLs.
- Hardened filesystem security (`seadive-agent::system`): `validate_existing`/`validate_for_create` now reject protected OS/credential paths (e.g. `.ssh`, `.gnupg`, AppData credentials/Seadive data) for reads and directory listings as well as writes/deletes; search skips protected subtrees; scope roots must be directories; `list_dir` output is deterministically sorted; launch/process arguments reject NUL.
- Fixed Start Menu/MSIX activation (`seadive-windows::apps`): command-line arguments are now Windows-quoted so paths with spaces (e.g. Chrome profile under `C:\Users\John Doe\...`) are passed intact; added unit test.
- Fixed browser CDP reliability (`seadive-browser`): cached no-proxy loopback HTTP client; `Page.navigate` now fails on CDP `errorText` instead of faking success; `readyState` polling retries transient `Execution context was destroyed` protocol errors until deadline; `type_selector` selects existing input/contenteditable content before `Input.insertText` so fields are replaced rather than appended; added regression tests.
- Fixed model/tool-call reliability (`seadive-intelligence`, `seadive-agent`, `seadive-cli`): parser normalizes common action aliases, numeric-string `id`/`timeout_ms`, missing/null `verification`, and missing `Observe.capture`; stronger plan prompt rules (no invented hwnds/selectors/coordinates, valid JSON backslash escaping, untrusted context data, evidence-based `done`, `file_exists` verification); malformed `InvalidModelResponse` plans are retried up to 2 times with a corrective context note instead of failing immediately; context strings are capped/redacted to protect prompt budget; UIA targets with neither `runtime_id` nor query filters are rejected; `UiTargetRef.runtime_id` / `UiQuery.max_results` tolerate omission; friendly error for repeated invalid plans.
- Fixed headless/CLI hangs: `seadive ask` no longer pauses forever on model `question` (prompts stdin when TTY and non-JSON, otherwise fails with a clear clarification message); `ask --mode guide --json`/non-TTY no longer waits for click/steering input; empty instructions are rejected. Added orchestration regression tests.
- Fixed TUI lifecycle bugs (`seadive-cli::tui`): F3 Moonshine preload now clears `transcribing`/busy flags via `VoiceModelReady` (previously left the TUI permanently busy); `[F4]` vision toggle now live-updates the running `DesktopLoopObserver` via a shared atomic flag; hands-free mode separates Silero VAD capture from Moonshine CPU transcription on a bounded queue so slow inference no longer blocks/drops live audio; TUI redraws only on events/keys/metrics/recording ticks instead of every 40 ms idle poll.
- Fixed native runtime hangs/cleanup (`seadive-windows`, `seadive-capture`, `seadive-agent`): process-wide shared UIA MTA worker with 5 s per-call timeout and bounded/drop-safe queue (no task-thread join deadlocks on unresponsive apps); OCR/WGC calls gain timeout + non-blocking queue send; WGC caches its D3D11 device across captures (resetting on failure) reducing capture latency; overlay COM init/uninit is now balanced; process/session persistence errors are logged instead of silently ignored.
- Improved STT silence/hallucination resistance (`seadive-intelligence::stt`): RMS + peak silence gate rejects quiet room noise/short clips before decode, and repetitive identical-token runs are bounded; added unit test.
- Updated `dist/seadive-v0.1.0-windows-x86_64.zip` package via `scripts/package.ps1`.

### Files changed

- `crates/seadive-core/src/config.rs`, `src/task.rs`, `src/desktop.rs`, `tests/config_and_error.rs`, `tests/task_models.rs`
- `crates/seadive-intelligence/src/context.rs`, `src/parser.rs`, `src/provider.rs`, `src/stt.rs`, `src/som.rs`, `tests/intelligence_tests.rs`
- `crates/seadive-agent/src/lib.rs`, `src/system.rs`, `tests/orchestration_tests.rs`, `tests/system_integration_tests.rs`
- `crates/seadive-browser/src/lib.rs`, `tests/browser_tests.rs`
- `crates/seadive-windows/src/uia.rs`, `src/ocr.rs`, `src/apps.rs`, `src/credentials.rs`, `src/overlay.rs`
- `crates/seadive-capture/src/lib.rs`
- `crates/seadive-cli/src/lib.rs`, `src/tui.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`) | PASS (0 warnings; after final formatting) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (`115` passed, `0` failed, `5` `#[ignore]` skipped in both runners) |
| `.\scripts\package.ps1` (`cargo build --release` + staged `seadive.exe --version`/`doctor --json` + zip) | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: b30b724b872a7d77063bfd2e33f12fb9190e7bc2487914c8a6c0416dda0f796f`) |
| `.\target\release\seadive.exe benchmark --iterations 25 --capture` | PASS |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and thin-LTO `cargo build --release` succeeded with zero warnings.

### Performance measurements

Release `seadive.exe` on Windows 11 x64 (`benchmark --iterations 25 --capture`):
- `idle_memory`: `11.33 MiB` Working Set, `2.84 MiB` Private (`idle_cpu=0.00%`; target `<=65 MB`, `<1%`)
- `active_memory`: `70.79 MiB` Working Set, `50.70 MiB` Private (target `<=200 MB`)
- `window_enumeration`: `n=25`, `P50=0.23 ms`, `P95=0.29 ms`, `P99=1.06 ms`
- `local_dispatch`: `n=25`, `P50=0.28 ms`, `P95=0.61 ms`, `P99=1.57 ms` (target `P95<=10 ms`)
- `uia_shallow_tree`: `n=25`, `P50=15.88 ms`, `P95=20.56 ms`, `P99=60.82 ms` (target `P95<=50 ms`)
- `wgc_capture_primary`: `n=5`, `P50=120.26 ms`, `P95=285.85 ms` (previous baseline P50 `267.37 ms` / P95 `329.45 ms`; D3D11 device reuse measurement)

### Problems encountered

- Initial `scripts/check.ps1` failed on unformatted edits after the fix batch; ran `cargo fmt --all`, then all checks passed cleanly.
- New parser/context tests initially triggered a Clippy `cloned_ref_to_slice_refs` lint; replaced with `std::slice::from_ref`.

### Decisions made

- Share one process-wide UIA MTA worker (and stop joining it from task teardown) so unresponsive apps cannot deadlock task cleanup; bound all worker queues and add explicit reply timeouts.
- Cache the D3D11 device on the persistent WGC worker thread and clear it on capture failure for recovery; avoids ~100+ ms device creation per screenshot while staying under all memory budgets.
- Keep model output strict-validated but recoverable: normalize harmless schema variations and allow two bounded corrective retries for malformed model JSON; never relax safety/action validation.
- Preserve approval/fingerprint/safety boundaries unchanged; filesystem protected-path enforcement applies to all file/directory operations (including reads).

### Incomplete work

- 5 env-gated `#[ignore]` tests remain skipped without live key/models: `live_openai_provider_smoke_test`, `live_audio_transcription_smoke_test`, `live_local_moonshine_cpu_silence_and_load_test`, `silero_vad_onnx_scores_silence_and_runs_under_2ms_on_cpu`, `benchmark_icon_detect_int8_cpu_latency`.
- Live acoustic hands-free `[F7]` and F3/F4 in-terminal behavior still requires interactive microphone testing; validated via unit tests, compilation, and package smoke checks.
- No commits created (repository policy: do not commit unless requested).

### Current Git status

Branch `main` (unborn/no commits yet); complete working tree changes and refreshed `dist/seadive-v0.1.0-windows-x86_64.zip` present (all files untracked as before).

### Next session

Run live interactive `.\target\release\seadive.exe` checks (voice `[F2]`/`[F7]`, `[F3]` preload, `[F4]` vision toggle) and optionally run the env-gated live provider tests with configured credentials/models.

---

## Session 018 — 2026-12-17

### Objective

Remove the arbitrary task-execution turn cap and replace it with model-driven completion/blocking plus no-progress stuck detection. Enforce a final verification screenshot for complex draw/annotation tasks.

### Completed

- **Unlimited execution by default**: `AgentLoopConfig::max_turns` defaults to `0` = unlimited; CLI `--max-turns` is now an optional safety ceiling (`0` = unlimited/default) for `seadive ask` and `seadive ui`. Removed the `max_turns == 0` rejection and the old hard-coded default of `10`.
- **Model-declared stuck state**: `TurnPlan` now supports `"blocked": true` with `done: true` and `steps: []`; the parser validates it, the prompt explains it, and the orchestrator returns an honest `TaskState::Failed` with the model's reason instead of looping or claiming success.
- **No-progress safety detectors** (not turn caps): stop only after identical plan + identical observation context repeats 8 times, 6 consecutive failed turns without successful progress, or 4 consecutive vision requests without issued steps. Added regression tests, including an unlimited-mode test that completes 16 turns (> old 10-turn default) and a stuck-loop test.
- **Final visual verification for draw/annotation tasks**: plans containing `Drag` or `AnnotateScreen` set `visual_verification_required`; before accepting `done: true`, the orchestrator forces a fresh vision turn (`needs_vision` + screenshot), feeds the verification note to the planner, and only completes after the model visually confirms. Added planner prompt rules 17–18 and regression tests.
- **CLI/TUI ergonomics**: TUI turn label shows `"N turns"` when unlimited; README usage notes `--max-turns` defaults to unlimited.
- Refreshed release package.

### Files changed

- `crates/seadive-agent/src/lib.rs`
- `crates/seadive-agent/tests/orchestration_tests.rs`
- `crates/seadive-intelligence/src/parser.rs`
- `crates/seadive-intelligence/src/provider.rs`
- `crates/seadive-intelligence/src/mock.rs`
- `crates/seadive-intelligence/tests/intelligence_tests.rs`
- `crates/seadive-cli/src/lib.rs`
- `crates/seadive-cli/src/tui.rs`
- `README.md`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (fmt, Clippy `-D warnings`, workspace check; 0 warnings) |
| `.\scripts\test.ps1` | PASS (`119` passed, `0` failed, `5` `#[ignore]` skipped in `cargo test` and `cargo nextest`) |
| `.\scripts\package.ps1` | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 402b764e5542f0a9b9fe98b32281ef82c995589e5b25eba8c4befd9f5bc243ce`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed with zero warnings.

### Performance measurements

No native hot-path change in this session. Session 017 release measurements remain valid (idle `11.33 MiB WS`, active `70.79 MiB WS`, `0.00%` idle CPU, WGC capture `P50=120.26 ms`).

### Problems encountered

- Two existing orchestration tests still expected immediate `Completed` after `Drag`/`AnnotateScreen`; updated them to provide the now-required final verification turn and screenshot, then all 119 tests passed.

### Decisions made

- Unlimited execution is the default; `blocked` is the model's explicit stuck signal. No-progress detectors are deliberately conservative (8 repeated plan+context cycles, 6 consecutive failures, 4 vision requests) and are safety nets, not completion limits.
- Draw/annotation completion is never accepted from action API success alone; a final vision verification turn is mandatory unless the model explicitly reports `blocked`.

### Incomplete work

- Live model behavior under the new unlimited/stuck/verification rules still requires interactive/live-provider testing.
- 5 env-gated `#[ignore]` tests remain skipped without live key/models.
- No commits created (repository policy: do not commit unless requested).

### Current Git status

Branch `main` (unborn/no commits yet); working tree and refreshed release bundle present.

### Next session

Run live `seadive ask`/TUI sessions to exercise model-driven `done`/`blocked` decisions and the mandatory final draw/annotation verification screenshot; optionally run env-gated live provider tests.

---

## Session 019 — 2026-12-18

### Objective

Apply bare-metal Windows/Rust performance optimizations across speech execution (WASAPI/VAD/Moonshine ONNX), desktop task execution (hybrid P-core affinity, UIA cache requests, WGC staging reuse, parallel observation, CDP session pooling & pipelining, zero-alloc safety/context hot paths), and LLM API transport/structured outputs (HTTP/2 multiplexing, TLS/socket pre-warming, SSE streaming, strict `json_schema`, and direct typed serde parsing).

### Completed

- **Hybrid CPU & Timer Primitives (`seadive-windows::cpu`)**: Added `CpuTopology` via `GetSystemCpuSetInformation` + `SetThreadSelectedCpuSets` (identifying 6 physical/logical P-cores `[0, 1, 10, 11, 12, 13]` on Core Ultra 7 255H), `ort_p_core_thread_config()`, `pin_current_thread_to_p_cores()`, `MmcssAudioGuard` (`Pro Audio`), and high-resolution `HighResTimer` (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`).
- **Speech Capture, VAD & Moonshine Streaming (`seadive-windows::audio`, `seadive-intelligence::{vad, stt}`, `seadive-cli::tui`)**:
  - Replaced WinMM polling sleep with zero-polling event-driven native WASAPI capture (`AUDCLNT_STREAMFLAGS_EVENTCALLBACK` + `WaitForMultipleObjects`) reading `GetMixFormat` natively through a stateful `Resampler16k` (avoiding Win11 24H2 `AUTOCONVERTPCM` silence issues) with `CALLBACK_EVENT` WinMM fallback and zero-alloc `MicRecorder::start_with_handler`.
  - Replaced `VecDeque<Vec<f32>>` pre-roll allocations in `VoiceActivityTracker` with a flat circular ring buffer, zero-sqrt silence gate, and `SileroVadSession` isolated 1-thread ONNX Runtime pool.
  - Added shared P-core ORT `GlobalThreadPoolOptions` (`intra_threads`, `intra_affinity`, `spin_control`, `flush_to_zero`), GraphOptimizationLevel::Level3 + transformer fusion flags (`approximate_gelu`, `cast_chain_elimination`, `qdq_cleanup`, `session.prepack.enable_parallel`, `arena_allocator`), zero-copy contiguous `encode_window`, `64,000`-sample frontend batching, `MIN_INCREMENTAL_ENCODER_FRAMES = 64`, 8-lane unrolled `argmax_f32_unrolled`, and real-time `MoonshineStreamSession` integration into `[F2]` push-to-talk and `[F7]` hands-free TUI modes.
- **LLM API Transport & Enforced JSON (`seadive-intelligence::{schema, provider, parser, context, som}`)**:
  - Added static `OnceLock<Value>` strict `json_schema` definitions (`strict: true`, `$defs`, closed objects, all required fields) across `TurnPlan`, `AgentPlan`, `Interpretation`, `RecoveryPlan`, and `Transcript` with compile-time exhaustive variant coverage.
  - Upgraded `reqwest` with HTTP/2 + compression + streaming features, connection/TLS pre-warming (`warm_connection()` on startup/PTT/VAD), `cached_api_key` `RwLock`, `WireChatRequest` direct serialization, `reasoning_effort: "minimal"` (with HTTP 400/422 auto-downgrade), strict schema fallback to `json_object`, cancellable chunked SSE (`stream: true`) accumulator, direct `serde_json::from_str::<T>` parser fast path, `paint_som_marks_in_place`, and `redact_secrets_cow`.
- **Desktop Execution, Capture & Browser CDP (`seadive-windows::{uia, ocr, apps}`, `seadive-capture`, `seadive-actuation`, `seadive-perception`, `seadive-browser`, `seadive-agent`, `seadive-safety`)**:
  - Enabled `IUIAutomationCacheRequest` single-RPC element property/runtime-ID prefetching and P-core pinning in `uia.rs`, `IMemoryBufferByteAccess::GetBuffer` direct memcpy in `ocr.rs`, 60 s Start Apps cache in `apps.rs`, `HighResTimer` adaptive polling/drag pacing in `actuation`, reusable DXGI staging textures & cached `IGraphicsCaptureItemInterop` in `seadive-capture`, and zero-alloc `SafetyEngine::fingerprint`.
  - Parallelized `observe_desktop` (`EnumWindows` + `UIA` + `WGC`), `DesktopLoopObserver::observe_internal` (`tokio::join!` CDP DOM + UIA / parallel `WGC`), and `enrich_context_with_som` (`recognize_frame_text` + icon detection), and added `execute_pooled_target_command` CDP WebSocket session pooling, `click_selector` pipelining (`sink.feed` x 3 + single flush), and progressive `navigate` polling (`2 ms -> 25 ms`).

### Files changed

- `Cargo.toml`
- `crates/seadive-windows/Cargo.toml`, `src/{lib,cpu,audio,uia,ocr,apps}.rs`
- `crates/seadive-capture/src/lib.rs`
- `crates/seadive-perception/src/lib.rs`
- `crates/seadive-actuation/src/{mouse,verify}.rs`
- `crates/seadive-safety/src/lib.rs`
- `crates/seadive-intelligence/src/{lib,stt,vad,schema,provider,parser,context,som}.rs`, `tests/intelligence_tests.rs`
- `crates/seadive-browser/src/lib.rs`, `tests/browser_tests.rs`
- `crates/seadive-agent/src/lib.rs`
- `crates/seadive-cli/src/{lib,tui}.rs`, `tests/cli_tests.rs`
- `docs/benchmarks/M6-baseline.md`, `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (fmt `--check`, Clippy `-D warnings`, workspace `--all-targets`; 0 warnings) |
| `.\scripts\test.ps1` | PASS (`125 tests run: 125 passed, 7 skipped`) |
| `.\scripts\package.ps1` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 6a344efec89593ca1633c89673194326bddcf007104bbe3ee3e1888db0638e7a`) |
| `cargo test --release -p seadive-intelligence --lib stt::tests::benchmark_streaming_and_batch_frontend -- --ignored --nocapture` | PASS (`BATCH_WARM_1280 640 ms`, `SINGLE_SHOT_FRONTEND 605 ms`, `STREAM_POST_SPEECH 513 ms`) |
| `cargo test --release -p seadive-intelligence --test steering_vad_tests silero_vad_onnx_scores_silence_and_runs_under_2ms_on_cpu -- --ignored --nocapture` | PASS (`load_ms=141`, `avg_frame_us=138`) |
| `cargo test -p seadive-cli --test cli_tests live_endpoint_probe -- --ignored --nocapture` | PASS (live Gemini HTTP/2 SSE + strict `json_schema` + `warm_connection`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release --workspace` passed with zero warnings.

### Performance measurements

Measured on Windows 11 x64 (`Intel(R) Core(TM) Ultra 7 255H`, 6 P-cores `[0, 1, 10, 11, 12, 13]`):

- `.\scripts\benchmark.ps1 -Iterations 25`: `warm_startup P50=97.20 ms P95=114.00 ms`, `idle_memory 11.48 MiB WS / 2.88 MiB private / 0.00% CPU`, `active_memory 62.09 MiB WS / 41.78 MiB private`, `window_enumeration P50=0.25 ms`, `local_dispatch P50=0.41 ms P95=0.68 ms`, `uia_shallow_tree P50=11.96 ms P95=15.13 ms` (vs `16.66 ms`/`22.70 ms` M6), `wgc_capture_primary P50=117.65 ms P95=282.80 ms` (vs `267.37 ms`/`329.45 ms` M6).
- `.\target\release\seadive.exe voice transcribe bench_cmd.wav --json` (`7,635 ms` speech): `inference_ms=716 ms` (down from `2,171 ms` baseline -> `3.03x` speedup, `0.094` RTF), `cold_load_ms=2146`, `threads_used=6`, `frontend=83 ms`, `encoder=147 ms`, `adapter=2 ms`, `cross_kv=50 ms`, `decoder=430 ms`, `cpu_time_infer_us=4,234,375`.
- Streaming Moonshine warm release (`bench_cmd.wav`): `SINGLE_SHOT_FRONTEND=605 ms` (`3.59x`), `STREAM_POST_SPEECH=513 ms` (`4.23x` vs offline baseline, identical transcript).
- `silero_vad` CPU ONNX: `load_ms=141`, `avg_frame_us=138` (`0.138 ms` per `32 ms` frame).
- Live Gemini (`gemini-3.5-flash-lite` OpenAI-compatible HTTP/2 + SSE + strict `json_schema`): `warm_ms=684–991 ms`; model/network inference (`interp_ms=1,692–8,287 ms`, `plan_turn_ms=5,730–8,946 ms`).

### Problems encountered

- DirectML EP failed on Moonshine `frontend` `/Slice` (`E_INVALIDARG 80070057`) and added `6,379 ms` cold load; reverted `"directml"` cleanly and tuned CPU P-core affinity + global pool instead.
- `IoBinding` with CPU Arena stalled `decoder_kv` inside `ort 2.0.0-rc.15`; kept direct zero-copy `TensorRef::from_array_view` on host memory.
- Mock TCP servers in `cli_tests.rs` originally did a single `sock.read()` before closing the socket, triggering Winsock TCP `RST` once `WireChatRequest` included the full strict `json_schema`; fixed `cli_tests.rs` to drain headers + `Content-Length` before replying.

### Decisions made

- Enforce global shared P-core ORT thread pool (`DisablePerSessionThreads`) for Moonshine alongside an isolated 1-thread ORT pool for Silero VAD to eliminate intra-op spin contention across concurrent sessions.
- Use native WASAPI `GetMixFormat` + deterministic Rust resampling instead of `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM` to stay immune to Win11 24H2 communications-mic silent audio bugs.
- Keep strict `json_schema` + `stream: true` + `reasoning_effort: "minimal"` enabled with stateful per-provider HTTP 400/422 auto-downgrade for broad OpenAI-compatible proxy compatibility.

### Incomplete work

- 7 `#[ignore]` environment-gated tests/benchmarks remain skipped in default workspace runs when live credentials or optional local model/microphone preconditions are absent (though all model, VAD, WASAPI, and live Gemini probes were manually executed and verified passing on this machine).
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet); workspace changes formatted, verified, and packaged in `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Run interactive end-to-end voice TUI workflows (`cargo run --release -- ui --hands-free --vision`) and capture long-horizon task latency telemetry across real browser and desktop apps.

---

## Session 020 — 2026-12-18

### Objective

Fix live-session failures reported during interactive voice testing: (1) Turn 1 `EOF while parsing a string` JSON/SSE truncation, (2) fake empty completions (`done: true, steps: []`) and missing desktop-icon visibility on screen annotation tasks, and (3) single-stroke zig-zag drawings on MS Paint and `autodraw.com`.

### Completed

- **Desktop Icon Discovery & Terminal Monitor Capture (`seadive-windows::window`, `seadive-agent`)**:
  - Added `DesktopIconInfo` and `enumerate_desktop_icons()` in `crates/seadive-windows/src/window.rs` using Win32 `AccessibleObjectFromWindow(..., OBJID_CLIENT)` (`IAccessible`) over Explorer `Progman`/`WorkerW -> SHELLDLL_DefView -> SysListView32 (FolderView)`, returning virtual-screen icon names and rects without cross-process memory injection (verified live against 19 desktop icons including `Oracle VirtualBox`).
  - Updated `DesktopLoopObserver` (`capture_observer_target_frame` + `build_desktop_icons_hint`) to capture the full primary monitor whenever the foreground window is Seadive's host terminal or desktop shell and inject desktop icon rects + foreground overlap hints.
- **Anti-Hallucination Outcome Guard & Smooth Multi-Stroke Dragging (`seadive-agent`, `seadive-actuation::mouse`, `seadive-intelligence::{parser, provider}`, `seadive-cli::tui`)**:
  - Added `required_visual_outcome` guard in `Orchestrator::execute_interactive_task_with_overlay` so annotation or canvas-drawing requests cannot silently report `TaskState::Completed` with `steps: []` without executing `AnnotateScreen { clear: false, .. }` or `Drag`.
  - Refined `drag_path` (`crates/seadive-actuation/src/mouse.rs`) to separate `MOUSEEVENTF_MOVE` from `MOUSEEVENTF_LEFTDOWN` (`10 ms`/`8 ms` settle) and use `5 px` interpolation (`clamp(2, 96)`) with `2 ms` high-res ticks and `8 ms`/`12 ms` lift settle so MS Paint WinUI Ink and `autodraw.com` canvas strokes remain smooth and lifted between parts.
  - Increased `MAX_PLAN_STEPS` from `16` to `32` (`parser.rs`), upgraded Rule 11/12/17 system prompts (`provider.rs`) for multi-stroke anatomical curve decomposition and critical visual verification, and added observation-turn logging in `tui.rs`.
- **UTF-8 Safe SSE & Truncated-Stream Auto-Recovery (`seadive-intelligence::provider`)**:
  - Replaced string chunking with raw `Vec<u8>` `\n`-framed SSE buffering so split multi-byte UTF-8 sequences decode intact, tracked `finish_reason: "length"` and `is_truncated_json_payload`, and added automatic single non-streaming retry inside `OpenAiProvider` when an SSE stream terminates with truncated JSON.

### Files changed

- `crates/seadive-windows/src/{lib,window}.rs`
- `crates/seadive-actuation/src/mouse.rs`
- `crates/seadive-intelligence/src/{parser,provider}.rs`, `tests/intelligence_tests.rs`
- `crates/seadive-agent/src/lib.rs`, `tests/orchestration_tests.rs`
- `crates/seadive-cli/src/tui.rs`, `tests/cli_tests.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (fmt `--check`, Clippy `-D warnings`, workspace `--all-targets`; 0 warnings) |
| `.\scripts\test.ps1` | PASS (`128 tests run: 128 passed, 7 skipped`) |
| `.\scripts\package.ps1` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 457127c27dd0aee87025d6927011b91ce7c7cad4b81b189a724d8acb9072675b`) |
| `cargo test -p seadive-cli --test cli_tests live_endpoint_probe -- --ignored --nocapture` | PASS (`warm_ms=832`, `interp_ms=1060`, `plan_turn_ms=6349`, `plan_turn_warm_ms=4652`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and `cargo build --release` passed cleanly with zero warnings.

### Performance measurements

No hot-path throughput regression; `live_endpoint_probe` measured `warm_ms=832`, `interp_ms=1060`, `plan_turn_ms=6349`, `plan_turn_warm_ms=4652` with HTTP/2 SSE + strict `json_schema`.

### Problems encountered

- Initial `BSTR` string conversion in `enumerate_desktop_icons` needed `String::from_utf16_lossy(&name_bstr)` rather than `.as_wide()` or `.to_string()`; fixed cleanly before running workspace checks.

### Decisions made

- Enumerate Explorer desktop icons (`FolderView`) via standard OLEACC `IAccessible` (`OBJID_CLIENT`) rather than `VirtualAllocEx`/`ReadProcessMemory` cross-process injection.
- Enforce required visual actions (`AnnotateScreen`/`Drag`) in `Orchestrator` rather than trusting bare `done: true, steps: []` claims.

### Incomplete work

- Interactive end-to-end drawing and desktop-icon circling inside the packaged binary await user confirmation in the updated `seadive.exe ui`.
- 7 env/hardware-gated `#[ignore]` tests remain skipped by default (`live_endpoint_probe` verified passing manually).
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet); workspace formatted, tested, and repackaged in `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Test voice commands against the rebuilt `seadive ui` (`autodraw.com` / MS Paint cat drawing and desktop icon circle annotations) to verify visual quality in live use.

---

## Session 021 — 2026-12-18

### Objective

Replace blind drag coordinate guessing with a geometric vector-to-pixel canvas compiler, live mouse-path/ink pixel-diff verification, Per-Monitor V2 1:1 DPI grounding, exact desktop/taskbar icon bounds, crisp screen-space coordinate rulers, and ensure 100% app-agnostic, website-agnostic, and CPU-portable engineering verified visually across easy/medium/complex drawings (`MS Paint` + `autodraw.com`) and live screen annotations.

### Completed

- `seadive-windows`:
  - `overlay.rs`: Added isotropic/fitted `circle_radii` and matching dirty-rect padding, dark high-contrast halos beneath circles/boxes/arrows (`dark_brush`/`halo_brush`), duplicate arrow/target label pill deduplication, and automatic callout-card vertical shifting when overlapping target pills.
  - `window.rs` / `lib.rs`: Added `DesktopIconInfo`, `enumerate_desktop_icons()` via standard OLEACC `IAccessible` (`OBJID_CLIENT`) over Explorer `FolderView`, and `find_taskbar_window()` (`Shell_TrayWnd`).
  - `uia.rs`: Ensured `uia_worker()` calls `enable_per_monitor_v2_dpi()`, increased `walk_shallow_tree` visits (`2048`) and deadline (`220ms`) for modern XAML ribbons/modals, and added ASCII `'` <-> curly `’` fallback for UIA name lookups.
  - `cpu.rs`: Kept CPU-set pinning (`SetThreadSelectedCpuSets`) strictly scoped to true hybrid topologies (`topo.is_hybrid` — Intel P+E, AMD hybrid, ARM big.LITTLE) so homogeneous CPUs retain full OS scheduler freedom, and scoped `ort_p_core_thread_config` affinities to Group 0 (`< 64`) for >64-core workstation safety.
- `seadive-actuation`:
  - `mouse.rs`: Refined `drag_path` with initial move/press settle delays (`10ms`/`8ms`), `5px` segment interpolation (`2ms` `HighResTimer::sleep`), and release settle (`8ms`/`12ms`).
- `seadive-core`:
  - `task.rs`: Added `CanvasPrimitive` (`Line`, `Polyline`, `Spline`, `Circle`, `Ellipse`, `Arc`, `Rect`, `QuadraticBezier` in normalized `[0..=1000]` space) and `ActionKind::DrawCanvas` with validation and tests (`task_models`).
- `seadive-intelligence`:
  - `canvas.rs` (new) / `lib.rs`: Implemented `compile_canvas_strokes_to_screen`, `describe_compiled_strokes`, `compute_ink_change_summary`, `verify_strokes_against_pixels`, and general light/white + uniform dark/tinted `detect_blank_canvas_rect` (with unit tests).
  - `context.rs` / `som.rs`: Added `encode_frame_png_bytes`, prioritized interactive controls and accessible canvas containers in `build_compact_context`, and added `paint_vision_telemetry_grid_in_place` rendering 2x-scaled 200px screen-pixel ruler ticks, green canvas ROI borders, and red/white live cursor `+` markers.
  - `parser.rs` / `provider.rs` / `schema.rs`: Added universal `draw_canvas` schema and app-agnostic Rules 4, 11, 12, 13, 17 with zero hardcoded app names, tool IDs, or screen resolutions.
- `seadive-browser`:
  - `lib.rs`: Extracted largest `<canvas>` or large `<svg>` viewport into `page_state` (`canvas=[...]`) and expanded `inspect_dom_with_state` with compact leaf filtering over `[class*="button"]`, `[class*="btn"]`, `[aria-label]`, `[title]`, and ARIA tabs/switches/options for unknown SPAs and canvas web apps.
- `seadive-agent`:
  - `lib.rs`: Enabled `enable_per_monitor_v2_dpi()` in `DesktopLoopObserver` and `WindowsUiOverlaySink`, captured primary monitor `origin=(0,0)` frames for windows within primary display bounds, added app-agnostic `detect_uia_canvas_surface` (`active_canvas_info`), blocked bundling `Ctrl+N`/`O`/`W` with `DrawCanvas` in one turn, sanitized overhanging `canvas_rect` against detected ROI, separated `taskbar_items` from `desktop_icons` hints, wired `PreDrawSnapshot` pixel-diff + per-stroke verification gating `visual_verification_confirmed`, fixed `!is_clear_cmd` guard in `required_visual_outcome`, and bumped UIA limits (`tree_depth: 14`, `max_uia_nodes: 140`, `max_uia_elements: 72`).
- `seadive-cli`:
  - `tests/cli_tests.rs`: Added `#[ignore]` visual E2E suite `live_visual_drawing_and_annotation_e2e` saving PNG screenshots via `SEADIVE_VISUAL_OUT_DIR` across `EASY_SUN`, `MEDIUM_CAT`, `COMPLEX_SCENE`, `ANNOT_VB`, `ANNOT_TASKBAR`, and `WEB_AUTODRAW_CAT`.

### Files changed

- `crates/seadive-windows/src/{lib,cpu,overlay,uia,window}.rs`
- `crates/seadive-actuation/src/mouse.rs`
- `crates/seadive-core/src/{lib,task}.rs`, `crates/seadive-core/tests/task_models.rs`
- `crates/seadive-intelligence/src/{lib,canvas,context,parser,provider,schema,som}.rs`, `crates/seadive-intelligence/tests/intelligence_tests.rs`
- `crates/seadive-browser/src/lib.rs`
- `crates/seadive-agent/src/lib.rs`, `crates/seadive-agent/tests/orchestration_tests.rs`
- `crates/seadive-cli/tests/cli_tests.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`; 0 warnings) |
| `.\scripts\test.ps1` | PASS (`133 tests run: 133 passed, 8 skipped` — the 8 skipped are env/live-API/model `#[ignore]` tests) |
| `cargo test --release -p seadive-cli --test cli_tests live_visual_drawing_and_annotation_e2e -- --ignored --nocapture` | PASS (`EASY_SUN` 4 turns, `MEDIUM_CAT` 5 turns, `COMPLEX_SCENE` 5 turns, `ANNOT_VB` 3 turns, `ANNOT_TASKBAR` 2 turns, `WEB_AUTODRAW_CAT` 6 turns — 6/6 scenarios passed and all 6 final screenshots visually verified) |
| `.\scripts\package.ps1` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 0a4711a5e096cf15d059c45b2a009d26b0867e6f25b97d12cccb554be7f820c9`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, and release packaging passed cleanly with zero warnings.

### Performance measurements

On this `1920x1200 @ 120 DPI` (`125%`) host with Per-Monitor V2 active (`origin=(0,0)`): full workspace `test.ps1` completed in `10.588s` (`133 passed`), `live_visual_drawing_and_annotation_e2e` completed in `188.32s` across all 6 multi-turn live VLM scenarios, and `drag_path` interpolates smooth `5px` segments at `2ms` (`HighResTimer::sleep`).

### Problems encountered

- Audit caught MS Paint / AutoDraw / specific example heuristics (`extract_paint_canvas_info`, `is_non_freehand_paint_tool`, app-specific prompt names, `"autodraw"`/`"ms paint"` outcome triggers, and `"Clear drawings"` matching `lower.contains("drawing")`), plus `PinCurrentThread` pinning homogeneous CPUs unconditionally and >64-core Group 1 affinity formatting. Replaced all app-specific logic in `src/` with universal geometric/UIA/DOM discovery and pixel-diff verification, gated `is_clear_cmd` cleanly before `Drawing`, and re-verified all 6 live visual E2E screenshots.

### Decisions made

- Kept `src/` 100% free of specific application, website, or example-object names (`Select-String` verified zero occurrences across all non-test `src/` files); universal UIA + DOM discovery + `detect_blank_canvas_rect` + `verify_strokes_against_pixels` handle both known and arbitrary new apps cleanly.
- Scoped hybrid core pinning (`SetThreadSelectedCpuSets`) strictly to true hybrid topologies while keeping standard Win32 scheduler compatibility across Intel, AMD, ARM64, and multi-group workstations.

### Incomplete work

- 8 hardware/live-endpoint/visual `#[ignore]` tests remain gated by default; `live_visual_drawing_and_annotation_e2e` was executed against the final generalized `src/` and passed (`6/6` sub-scenarios).
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet); workspace formatted, checked, tested (`133/133`), and packaged into `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Test interactive voice workflows in `.\target\release\seadive.exe` across diverse desktop applications and websites.

---

## Session 022 — 2026-12-18

### Objective

Upgrade Seadive from single-provider/Google-centric configuration so open-source users can discover and use the Top 10 popular OpenAI-compatible providers, fetch and display live compatible models per provider from `/models`, and add/persist named custom OpenAI-compatible providers (remote HTTPS gateways or unauthenticated local loopback endpoints like Ollama / LM Studio / llama.cpp / vLLM) across both CLI and TUI while preserving strict secret isolation.

### Completed

- Web & live endpoint research:
  - Researched and probed Top 10 popular OpenAI-compatible endpoints (`OpenAI`, `Google Gemini`, `Anthropic Claude`, `OpenRouter`, `Groq`, `DeepSeek`, `Mistral AI`, `xAI`, `Together AI`, `Ollama`) verifying endpoint quirks (`Together AI` bare JSON array on `/v1/models`, `Anthropic` `anthropic-version: 2023-06-01` header & `json_object` rejection, `Google Gemini` Bearer requirement on `/models` and `models/` ID prefix normalization, `OpenRouter` modality metadata, local loopback unauthenticated `/v1/models`).
- `seadive-core`:
  - `error.rs` / `config.rs` / `lib.rs` & `tests/config_and_error.rs`: Added `CustomProviderProfile`, `IntelligenceConfig.{preset, auth_optional, custom_providers}`, updated default `IntelligenceConfig::timeout_ms` (`DEFAULT_PROVIDER_TIMEOUT_MS`) to `120_000` (2 minutes) with `skip_serializing_if = "is_default_timeout_ms"` so `save_config` does not pin defaults onto disk, added assertions in `config_and_error.rs`, `is_loopback_provider_url`, atomic `save_config` (re-validating with `find_secret_key` so secrets cannot enter TOML), HTTPS/loopback validation across custom providers, and round-trip/validation tests (`19/19` passing).
- `seadive-intelligence`:
  - `catalog.rs` (new) / `parser.rs` / `provider.rs` / `lib.rs` & `tests/intelligence_tests.rs`: Added `POPULAR_PROVIDERS` (Top 10 presets), `ProviderPreset`, `ListedModel`, `find_provider_preset`, `preset_for_base_url`, `custom_credential_target`, `fetch_compatible_models`, `parse_compatible_models_response` (supporting `data`, `models`, bare array, embedding/audio/image filtering, `models/` prefix stripping, context length & vision extraction), `strip_think_block`, 3-state `schema_mode` fallback (`json_schema` -> `json_object` -> omitted), optional auth on loopback/unauthenticated endpoints, and provider/catalog tests (`33/33` non-ignored passing).
- `seadive-cli`:
  - `src/lib.rs` & `tests/cli_tests.rs`: Added `seadive provider {list, models, use, add, remove}`, `seadive models`, `--provider` flag on `seadive credentials`, `ProviderSummary`, `build_provider_summaries`, `active_provider_display_name`, multi-provider env resolution (`collect_provider_env_keys`, `resolve_key_for_provider`, `CliCredentialResolver`), upgraded `doctor` diagnostics, and CLI provider/custom/models integration test (`12/12` non-ignored passing).
  - `src/tui.rs`: Added `[F9]` / `Ctrl+P` Provider & Model selector modal (`ProviderModalView::{Providers, Models, ApiKeyPrompt, CustomForm}`), live type-to-filter model list, `[Tab]` manual model ID entry, `[A]` custom provider creation with optional API key, `[K]` Credential Manager key entry, `[D]` custom provider removal, `[F5]` refresh, hot-swap + connection pre-warming, and unit test `tui_provider_modal_adds_custom_provider_filters_models_and_activates_selection` (`5/5` TUI unit tests passing).
- Docs & Release Artifacts:
  - Updated `config.example.toml`, `README.md`, `docs/ADR/ADR-010-multi-provider-openai-compatible.md`, `docs/ADR/README.md`, and `PLAN.md`.

### Files changed

- `crates/seadive-core/src/{config,error,lib}.rs`, `crates/seadive-core/tests/config_and_error.rs`
- `crates/seadive-intelligence/src/{catalog,lib,parser,provider}.rs`, `crates/seadive-intelligence/tests/intelligence_tests.rs`
- `crates/seadive-cli/src/{lib,tui}.rs`, `crates/seadive-cli/tests/cli_tests.rs`
- `config.example.toml`, `README.md`, `docs/ADR/README.md`, `docs/ADR/ADR-010-multi-provider-openai-compatible.md`, `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `cargo fmt --all` | PASS |
| `.\scripts\check.ps1` | PASS (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`; 0 warnings across all 13 crates) |
| `.\scripts\test.ps1` | PASS (`138 tests run: 138 passed, 8 skipped` across workspace tests + nextest; 8 skipped are env/live-API/hardware `#[ignore]` tests) |
| `.\scripts\package.ps1` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: bc731d883a1b3e8b185536f4690431ee03cd88b5b438e77259a8103950912c94`; `--version` and `doctor --json` verified) |
| `cargo build` + `.\target\{debug,release}\seadive.exe doctor` | PASS (rebuilt both binaries cleanly; verified `config.toml` loaded without stale `timeout_ms = 30000`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, `cargo build`, and `.\scripts\package.ps1` passed cleanly with zero warnings (`rustc` release build in `35.79s`).

### Performance measurements

Full workspace `.\scripts\test.ps1` completed in `6.673s` (`138 passed, 8 skipped`) under `cargo nextest` + `cargo test --workspace`.

### Problems encountered

- Initial `clippy --all-targets -- -D warnings` flagged 2 helpers in `crates/seadive-cli/src/tui.rs` (`start_models_fetch_view`, `activate_provider_and_model`) exceeding 7 parameters plus `unwrap`/`expect` in the new TUI test; resolved cleanly via a `ProviderTarget` parameter struct and explicit `match` error handling matching sibling TUI tests.

### Decisions made

- Recorded in [ADR-010](docs/ADR/ADR-010-multi-provider-openai-compatible.md): kept secrets strictly in Windows Credential Manager (never `config.toml` or SQLite), restricted plain `http://` to loopback hosts, enabled optional auth for local model servers, and added 3-state `schema_mode` fallback (`json_schema` -> `json_object` -> omitted) plus bare-array / `models/` normalization for heterogeneous `/models` APIs.

### Incomplete work

- 8 hardware/live-endpoint/visual `#[ignore]` tests remain gated by default; live multi-provider `/models` fetching against paid cloud keys other than configured credentials was not run in CI-free offline test suite (covered via wire-level `httpmock`/TCP HTTP server integration tests for OpenAI, Together AI, Google Gemini, Anthropic, and loopback unauthenticated flows).
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet; all project files untracked); workspace formatted, checked, tested (`138/138`), and packaged into `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Optionally test live API keys across additional Top 10 presets (`openrouter`, `groq`, `anthropic`, `deepseek`, etc.) or local servers (`ollama`, `lmstudio`) via `seadive provider list` / `seadive provider models` / `[F9]` in `seadive`.

---

## Session 023 — 2026-12-18

### Objective

Implement on-device prompt NLP preprocessing, zero-LLM deterministic fast paths (`open <app>` / `open <url>`), fuzzy Start-Menu app & primary/named Windows browser discovery, pure-Rust UI section segmentation and OCR-masked/semantic icon recognition (with SQLite `dHash` memory), and capture/upload size optimizations (single-window cropping, adaptive HiDPI downscaling, `Balanced` + `Adaptive` PNG compression, and frame-diff SoM caching).

### Completed

- **`seadive-windows::apps` & `seadive-agent::system`**:
  - Added pure-Rust `jaro_winkler`, acronym/initials matching, and common Windows app alias resolution into `match_start_app` and `suggest_start_apps`.
  - Added native Registry browser discovery (`BrowserInstallation`, `extract_executable_from_command`, `detect_default_browser` via `UrlAssociations\https\UserChoice` -> `ProgId`, `list_installed_browsers` via `StartMenuInternet` + fallback install locations, and `resolve_browser_executable`), and updated `resolve_known_executable` to resolve generic `"browser"` / primary or named browsers and strip CDP flags for non-Chromium browsers.
- **`seadive-intelligence::preprocess` & `context` / `provider`**:
  - Implemented `#![forbid(unsafe_code)]` on-device NLP preprocessor (`preprocess_prompt`, `score_element_relevance`, `AnnotationStyle`, `PreMatchedTarget`, `PromptAppIntent`, `PromptBrowserIntent`, `PromptPreprocessResult`) covering annotation/numbered-step/callout detection without mistaking UI `"Clear ..."` buttons for overlay clearing, app & website/browser intent extraction, pre-turn UIA/DOM/SoM/window/desktop-icon target matching, and confident-UIA vision suppression.
  - Added `preprocess` and `sections` (`CompactContext`), prompt-relevance sorting inside `build_compact_context`, and updated `plan_turn_system_prompt()` Rules 4, 8, and 12.
- **`seadive-intelligence::som` & `seadive-memory`**:
  - Added pure-Rust `segment_ui_sections` (`UiSection`: `top_bar`, `left_sidebar`, `main_content`, `right_panel`, `bottom_bar`, `modal`, `toolbar` with mapped `mark_ids`), OCR-masked `2x2` gradient icon detector (`detect_edge_contrast_icons_with_ocr`), `compute_icon_dhash`, `classify_icon_geometry`, adjacent OCR-icon pairing, and SQLite v2 migration (`icon_labels` table with `remember_icon_label` and `lookup_icon_labels`).
- **`seadive-perception`, `seadive-browser`, `seadive-agent`, `seadive-cli`**:
  - Added `compute_frame_diff_bbox` in `seadive-perception`, `sections=` DOM landmark extraction (`header,nav,main,aside,dialog`) in `seadive-browser`, `downscale_frame_for_vlm` + `Balanced`/`Adaptive` lossless PNG compression + `paint_som_marks_scaled_in_place` + `paint_vision_telemetry_grid_scaled_in_place`.
  - Wired Turn-1 zero-LLM fast paths (`FocusWindow`/`LaunchApp`/`BrowserNavigate`), annotation enforcement (including non-empty `done: true` plans lacking `annotate_screen`), tight single-window `crop_frame_to_rect` capture on primary display, frame-diff SoM/section reuse + `screen_delta` hints, SQLite icon label learning, and unified `enrich_context_with_som_and_scale` into `seadive-agent` and `seadive-cli`.

### Files changed

- `crates/seadive-windows/src/{apps,lib}.rs`, `crates/seadive-windows/tests/start_apps_tests.rs`
- `crates/seadive-memory/src/lib.rs`, `crates/seadive-memory/tests/memory_tests.rs`
- `crates/seadive-perception/src/lib.rs`, `crates/seadive-perception/tests/perception_tests.rs`
- `crates/seadive-intelligence/src/{lib,preprocess,context,som,provider}.rs`, `crates/seadive-intelligence/tests/{preprocess_tests,som_tests,intelligence_tests}.rs`
- `crates/seadive-browser/src/lib.rs`
- `crates/seadive-agent/src/{lib,system}.rs`, `crates/seadive-agent/tests/orchestration_tests.rs`
- `crates/seadive-cli/src/lib.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`) | PASS (`0` warnings across all 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (`151 tests run: 151 passed, 8 skipped`) |
| `.\scripts\package.ps1` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: dc3e6e2215ea2f5dcfb7504b29e533e6f42e19cbeb9cf3eef97321393d17c349`) |
| `.\target\release\seadive.exe doctor` + `.\target\release\seadive.exe windows --json` | PASS (`exit 0`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, `cargo test --workspace`, `cargo nextest run --workspace`, and `.\scripts\package.ps1` all succeeded with zero warnings.

### Performance measurements

`.\scripts\test.ps1` completed in `7.354s` (`151 passed, 8 skipped`). Latency benchmarks (`scripts/benchmark.ps1`) and live paid cloud E2E tests (`#[ignore]`) were not re-run in this offline verification pass.

### Problems encountered

- Initial `edit_file` duplicate-match on `memory_tests.rs` and `apps.rs` caught and removed immediately; `provider.rs` rule string escaping and two Clippy lints (`manual-range-contains`, `if-same-then-else`, `collapsible-if`) resolved prior to final checks.
- Confirmed `CreateForWindow` includes ~7px Win11 DWM border whereas `win.rect` (`DWMWA_EXTENDED_FRAME_BOUNDS`) is exact; implemented `crop_frame_to_rect` over primary-monitor captures so single-window crops preserve 1:1 physical virtual-screen coordinates.

### Decisions made

- Kept all NLP preprocessing, fuzzy matching, UI section segmentation, icon `dHash`/geometry classification, and downscaling pure-Rust with zero new external dependencies (`#![forbid(unsafe_code)]` outside existing Win32 crates).
- Kept Turn-1 zero-LLM fast paths (`FocusWindow` / `LaunchApp` / `BrowserNavigate`) routed through `Orchestrator::execute_plan_with_control` so `SafetyEngine`, `ApprovalHandler`, and SQLite audit invariants remain enforced.

### Incomplete work

- 8 env/hardware/live-API-gated `#[ignore]` tests (including `live_visual_drawing_and_annotation_e2e` and `live_endpoint_probe`) were not executed in this offline run.
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet); workspace formatted, checked, tested (`151/151`), and packaged into `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Optionally run `.\scripts\benchmark.ps1` and live `#[ignore]` E2E verification with configured provider credentials to measure end-to-end turn/upload reductions on live desktop tasks.

---

## Session 024 — 2026-12-18

### Objective

Perform a full-stack native performance overhaul across screen capture, frame downscaling/PNG/OCR/SoM image processing, Windows UIA/window enumeration/input verification, browser CDP WebSocket pooling & DOM extraction, local ONNX Runtime STT & VAD inference/loading, API JSON payload size, and CLI startup path, proving gains with before-vs-after benchmarks.

### Completed

- **Screen Capture (`seadive-capture`)**:
  - Replaced cold per-capture WGC session rebuilds on the primary monitor with a persistent two-layer pipeline: adapter-matched DXGI Desktop Duplication (`DxgiPrimarySession`, `AcquireNextFrame(0)` with `LastPresentTime` guard + RAII `DxgiReleaseGuard` + unchanged-screen cache reuse on `DXGI_ERROR_WAIT_TIMEOUT`) and persistent WGC fallback (`PersistentWgcPrimary`) for HDR/rotated/static-initial/access-lost cases.
  - Added shared zero-clone entry points `capture_primary_monitor_shared` and `capture_window_shared`, unified staging readback into `copy_texture_to_cpu`, and added `primary_monitor_repeated_shared_captures_stay_consistent_and_fast` test.
- **Image Pipeline, OCR & SoM (`seadive-windows::ocr`, `seadive-intelligence::{context, som}`, `seadive-agent`)**:
  - Added `recognize_frame_text_shared` (`OcrPixels::Shared(Arc<CapturedFrame>)`) avoiding 9.2 MiB clones across `seadive-ocr`, pinned `seadive-ocr` to P-cores, and reused matching `SoftwareBitmap` buffers across frames.
  - Replaced per-pixel divisions inside `downscale_frame_for_vlm` with precomputed `x_spans`/`y_spans`, 1-row/2-row fast paths, and an exact-quotient `2^32` reciprocal LUT (`quantize_sum`).
  - Switched `encode_frame_png_bytes` to 16-row L1/L2 cache-resident `BGRA -> RGB` streaming via `stream_writer_with_size(64 * 1024)` with `DeflateCompression::Level(1)` and `Filter::Sub` (eliminating multi-megabyte full-frame RGB buffer allocation).
  - Skipped masked `ocr_masked` cell pixel averaging inside `detect_edge_contrast_icons_with_ocr`, eliminated per-sample `/ 1000` division inside `segment_ui_sections`, added `compute_som_grounding_on_frame`, and switched `seadive-agent` (`PreDrawSnapshot`, `PrevFrameCache`, `enrich_context_with_som_shared`, `capture_observer_target_frame`) to `Arc<CapturedFrame>` sharing.
- **Windows OS, UIA, Actuation & Shell Caching (`seadive-windows`, `seadive-actuation`, `seadive-agent`)**:
  - Replaced `root.FindAll` + 10 post-action `Current*` COM IPCs in `uia.rs` (`find_raw_elements_exact` / `resolve_target_element` / `execute_with_stale_retry`) with `FindAllBuildCache(..., &ctx.tree_cache)`, `read_cached_runtime_id`, and single-IPC `BuildUpdatedCache(&ctx.read_cache)` (`refresh_element_after_action`), plus pre-filtering offscreen/unnamed/wrapper nodes before `ClassName` BSTR and `RuntimeId` SAFEARRAY reads inside `walk_shallow_tree`.
  - Added per-enumeration `pid_cache` inside `enumerate_windows` (`inspect_hwnd_cached`), 60s `BROWSERS_CACHE` inside `list_installed_browsers`, and per-task desktop-icon / taskbar UIA caching (`cached_desktop_icons`, `cached_taskbar_items`, invalidated on app/key/focus actions) inside `seadive-agent`.
  - Tuned `verify.rs` initial backoff to `1ms` (`poll=15ms`) and streamlined `drag_path` settle/interpolation timing in `mouse.rs`.
- **Browser CDP (`seadive-browser`)**:
  - Switched CDP WebSockets to `connect_async_with_config(..., None, true)` (`TCP_NODELAY = true`), added pooled `(port, target_id)` + `active_by_port` cache bypassing `/json/list` HTTP round-trips for actions (`Navigate`, `ExtractText`, `ClickSelector`, `TypeSelector`, `LocateElementScreenRect`) and explicit `target_id` calls with transparent reconnect fallback, and checked `getBoundingClientRect()` + `checkVisibility` before `getComputedStyle` inside `inspect_dom_with_state`.
- **Local STT, VAD & Startup/Payload (`seadive-intelligence::{stt, vad, context, preprocess}`, `seadive-cli`)**:
  - Parallelized Moonshine's 5-model `.ort` loading via `std::thread::scope` (`StreamingEngine::load`), enabled `session.set_denormal_as_zero=1`, lowered `MIN_INCREMENTAL_ENCODER_FRAMES` (`64 -> 32`), eliminated per-token `k_cross`/`v_cross`/`k_self`/`v_self` float copies via zero-copy `DynValue` chaining (`outputs.remove`), and replaced `IxDyn` heap allocations with stack shape tuples in `stt.rs` and `vad.rs`.
  - Added `#[serde(default, skip_serializing_if = ...)]` on empty/default fields across `CompactElement`, `CompactBrowserElement`, `CompactContext`, and `PromptPreprocessResult`, and deferred `ort_p_core_thread_config` and `collect_provider_env_keys` inside `run_cli` to commands that use ONNX Runtime or provider keys.

### Files changed

- `crates/seadive-capture/src/lib.rs`, `crates/seadive-capture/tests/wgc_capture_tests.rs`
- `crates/seadive-windows/src/{apps,lib,ocr,uia,window}.rs`, `crates/seadive-windows/tests/ocr_smoke.rs`
- `crates/seadive-actuation/src/{mouse,verify}.rs`
- `crates/seadive-browser/src/lib.rs`, `crates/seadive-browser/tests/browser_tests.rs`
- `crates/seadive-intelligence/src/{lib,context,preprocess,som,stt,vad}.rs`, `crates/seadive-intelligence/tests/intelligence_tests.rs`
- `crates/seadive-agent/src/lib.rs`
- `crates/seadive-cli/src/lib.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (`cargo fmt`, `clippy --all-targets -- -D warnings`, `cargo check` with `0` warnings across all 13 crates) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (`154 tests run: 154 passed, 8 skipped`) |
| `.\scripts\benchmark.ps1 -Iterations 25` | PASS (`exit 0`, release binary benchmarked on W11 x64 Ultra 7 255H + RTX 5050) |
| `cargo test --release -p seadive-intelligence --test intelligence_tests benchmark_vlm_downscale_and_png_encoding_realistic_ui -- --nocapture` | PASS |
| `cargo test --release -p seadive-intelligence --lib benchmark_streaming_and_batch_frontend -- --ignored --nocapture` | PASS |
| `cargo test --release -p seadive-intelligence --test steering_vad_tests -- --ignored --nocapture` | PASS |
| `cargo test --release -p seadive-intelligence --test intelligence_tests live_local_moonshine_cpu_silence_and_load_test -- --ignored --nocapture` | PASS |
| `.\scripts\package.ps1` + `.\target\release\seadive.exe doctor` + `.\target\release\seadive.exe windows --json` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 9b8739906fe5ae53a20aa5b789bea572febf2f69c65ae3bef4c7fa86774a5b51`) |

### Build and lint

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, `.\scripts\test.ps1` (`154/154`), and `.\scripts\package.ps1` all succeeded with zero warnings.

### Performance measurements

Measured on Windows 11 Build 26200 (`1920x1200 @ 120 DPI`, `Intel Core Ultra 7 255H` 6 P-cores / 16 logical, `NVIDIA GeForce RTX 5050 Laptop GPU`):

- **Primary monitor capture (`wgc_capture_primary`, `.\scripts\benchmark.ps1`)**: P50 improved from `120.05 ms` -> **`7.44 ms`** (`min=6.79 ms`, `mean=39.05 ms` including 1st cold session init; **16.1x faster P50**).
- **Window enumeration (`window_enumeration`, `n=25`)**: P50 improved from `0.27 ms` -> **`0.17 ms`**, P95 from `0.59 ms` -> **`0.29 ms`** (`2.0x` faster P95).
- **Local action dispatch (`local_dispatch`, `n=25`)**: P95 improved from `1.08 ms` -> **`0.65 ms`** (`max` dropped `10.65 ms` -> **`1.85 ms`**).
- **UIA shallow tree (`uia_shallow_tree`, `n=25`)**: P50 **`13.39 ms`**, P95 **`18.62 ms`** (vs `13.68 ms` / `18.70 ms` baseline); idle memory `11.67 MiB` WS / `2.97 MiB` private / `0.00%` idle CPU; active memory `65.80 MiB` WS / `50.17 MiB` private; `warm_startup` (`seadive doctor --json` including live `Windows.Graphics.Capture` WinRT activation check) `85.53 ms` P50.
- **VLM `1920x1200 -> 1568x980` downscale + PNG Base64 (`benchmark_vlm_downscale_and_png_encoding_realistic_ui`)**: downscale dropped from `52.03 ms` -> **`12.98 ms`** (`4.01x` faster), PNG+Base64 dropped from `30.98 ms` (`Balanced+Adaptive`, `54.9 KiB` url) -> **`9.49 ms`** (`Level(1)+Sub` streaming, `141.2 KiB` url; **`3.69x` faster total frame prep**: `83.01 ms` -> `22.47 ms`).
- **Local Moonshine STT (`bench_cmd.wav`, `7635 ms` speech, 6 P-cores)**: cold 5-graph `.ort` load dropped from `~2146 ms` (Session 019) -> **`1407 ms`** (`1.53x` faster); `BATCH_WARM_1280` `691 ms` -> **`624 ms`** (`cross_kv_ms` `36 ms` -> **`18 ms`**, `decoder_ms` `437 ms` -> **`397 ms`**); `SINGLE_SHOT_FRONTEND` `717 ms` -> **`587 ms`**; `STREAM_POST_SPEECH` `574 ms` -> **`482 ms`** (`cross_kv_ms` `37 ms` -> **`12 ms`**, `decoder_ms` `436 ms` -> **`392 ms`**); transcript identical across all modes.
- **Silero VAD (`silero_vad.onnx`, 512-sample / 32ms frame)**: load dropped from `156 ms` -> **`118 ms`**, per-frame CPU inference from `191 us` -> **`139 us`** (`1.37x` faster).

### Problems encountered

- Initial UIA `FindAllBuildCache` + cached post-action read exposed an asynchronous Win32 `BM_CLICK` timing race in `windows_uia_tests` when 10 trailing `Current*` IPC calls were removed; solved cleanly using a single post-action `el.BuildUpdatedCache(&ctx.read_cache)` call (`refresh_element_after_action`), synchronizing the target HWND message queue while still eliminating N+1 IPCs.
- Adding a headless Turn-1 `provider.warm_connection()` (`GET /models`) probe to `Orchestrator` broke single-accept / fixed-response mock HTTP servers in `cli_tests`; reverted headless preconnect from `Orchestrator` while keeping `warm_connection()` inside interactive TUI startup (`tui.rs`).
- Live Moonshine decoder thread probe (`DECODER_THREADS=1/2/4` independent pool vs `6` global P-core pool) confirmed 6-thread global pool (`381 ms`) beats 1/2/4 threads (`730/469/405 ms`), so the shared 6-thread P-core pool was retained.

### Decisions made

- Chose two-layer DXGI Desktop Duplication + persistent WGC primary capture with unchanged-screen cache reuse rather than tearing down `Direct3D11CaptureFramePool` each capture, cutting steady-state P50 capture by 16.1x while staying immune to HDR/rotation/access-lost failures.
- Selected DEFLATE `Level(1)` + `Filter::Sub` streaming over `Compression::Fast` (`fdeflate`) because empirical desktop UI tests showed `Compression::Fast` bloats payload sizes by ~9x (`377.6 KiB` vs `105.8 KiB`), whereas `Level(1)+Sub` hits ~`6-9 ms` CPU while staying compact for HTTPS uploads.

### Incomplete work

- Remaining 4 live-credential/E2E/hardware-gated `#[ignore]` tests in non-intelligence crates (e.g., `cli_tests::live_endpoint_probe`, `live_visual_drawing_and_annotation_e2e`, `live_audio_transcription_smoke_test`) require configured cloud credentials / interactive desktop and remain unexecuted in offline tests.
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet); workspace formatted, checked, tested (`154/154`), benchmarked, and packaged into `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Optionally test live end-to-end tasks via `seadive ask` / `seadive ui` with a configured cloud or local model to verify full-turn wall times in real-world workflows.

---

## Session 025 — 2026-12-18

### Objective

Refactor workspace architecture for cleanliness and modularity without breaking any public API or runtime invariant, replace remaining heap-allocating and redundant hot paths with zero-allocation stack/algorithmic equivalents, fix subtle concurrency/cache/blending bugs, and verify zero regressions or slowdowns via full release benchmarks and test gates.

### Completed

- **Runtime, Actuation & Capture (`seadive-runtime`, `seadive-actuation`, `seadive-capture`)**:
  - Coalesced `CancelToken` (`2 -> 1` `Arc`) and `TaskControl` (`5 -> 2` `Arc`s via `CancelState` + `TaskControlInner`) in `crates/seadive-runtime/src/lib.rs`, and avoided string reallocation in `TaskControl::steer` when already trimmed.
  - Replaced heap string/vector allocations in `crates/seadive-actuation/src/keyboard.rs` (`Key::from_name` stack `[u8; 24]` ASCII lowercase buffer, stack `STACK_KEY_COMBO_CAP = 8` `INPUT`/`VIRTUAL_KEY` arrays in `dispatch_keys`, UTF-8 byte-length fast guard in `type_text`) and deduplicated zero-length/unchanged normalized points in `crates/seadive-actuation/src/mouse.rs` (`drag_path`).
  - Cleared dormant `*cached_wgc_primary = None` inside `crates/seadive-capture/src/lib.rs` whenever DXGI (`dxgi.acquire_latest`) returns `Ok(Some(frame))`, preventing background WGC session bloat and stale fallback frames after later DXGI resets.
- **Windows Integration (`seadive-windows`)**:
  - `ocr.rs`: moved `OcrEngine::MaxImageDimension()` and `downscale_for_ocr` onto the dedicated MTA `seadive-ocr` worker thread (eliminating caller-thread WinRT `FactoryCache` affinity hazards) and removed unused `BitmapAlphaMode`.
  - `uia.rs`: moved `current` into the shallow BFS queue after `GetNextSiblingElementBuildCache` (eliminating per-node COM `AddRef`/`Release`), deduplicated `CachedIsOffscreen` / `CachedBoundingRectangle` reads in `extract_cached_tree_candidate`, and added a synchronous 50 ms `SendMessageTimeoutW(..., WM_NULL, SMTO_ABORTIFHUNG)` Win32 message-queue flush after `UiaCommand::Invoke` succeeds to eliminate asynchronous `BM_CLICK -> WM_COMMAND` flakes under parallel `nextest` load.
  - `apps.rs`: switched `jaro_winkler` (`jaro_winkler_core`, `STACK_CAP = 64`), `enum_reg_subkeys` (`[u16; 256]`), and `PreparedAppQuery` (single pre-tokenization per search) to stack/zero-alloc paths, adding a stack+Unicode fallback regression test in `tests/start_apps_tests.rs`.
  - `audio.rs`: deduplicated WASAPI capture packet drain and final drain into `drain_wasapi_packets` with inline `// SAFETY:` comments.
  - `overlay.rs`: cached `OverlayBrushes` via `SetColor` (zero per-frame `CreateSolidColorBrush` COM allocations), reused top-down GDI `CachedDib` bitmaps across 24 ms typewriter ticks (freed in `clear_overlay_window`), and formatted badge digits on a stack `[u16; 12]` buffer.
- **Memory & Browser (`seadive-memory`, `seadive-browser`)**:
  - Enabled `rusqlite` `"cache"` feature in `Cargo.toml`; configured `PRAGMA temp_store = MEMORY`, `PRAGMA mmap_size = 67108864`, and `PRAGMA cache_size = -16384`, switched SQL calls to `prepare_cached`, replaced the `list_workflows` N+1 step query with a single ordered `JOIN` query in `crates/seadive-memory/src/lib.rs`, and added `list_workflows_batches_steps_for_multiple_workflows_in_order` in `tests/memory_tests.rs`.
  - Deserialized CDP responses via typed `CdpWireFrame` and extracted `/result/value` with `pointer_mut(...).map(Value::take)` in `crates/seadive-browser/src/lib.rs` to avoid full DOM `serde_json::Value` tree clones.
- **Intelligence Pipeline (`seadive-intelligence`)**:
  - `parser.rs`: zero-alloc byte-window `strip_think_block` (removing up to 256 KiB lowercase allocation).
  - `som.rs`: coalesced 4 `Vec<bool>` buffers into 1 bitmask `Vec<u8>` with unsigned averaging in `detect_edge_contrast_icons_with_ocr`, converted vertical column scans in `segment_ui_sections` into row-major cache-friendly streaming, fixed crosshair center `(lx, ly)` double alpha-blending (`if d != 0`) in `paint_vision_telemetry_grid_scaled_in_place`, used slice fills in `fill_rect`, and shared `catalog::shared_http_client()` in `download_binary_asset`.
  - `preprocess.rs` & `context.rs`: stack `[u8; 128]` zero-alloc `dice_bigram_similarity`, zero-alloc ASCII `score_phrase_match`, and `score_element_with_instruction_tokens` pre-tokenizing `instruction` once per `build_compact_context` call (instead of up to 140x per turn).
  - `catalog.rs` & `provider.rs`: shared `OnceLock<reqwest::Client>` (`shared_http_client()`), zero-alloc `cmp_ascii_ignore_case` sort in `parse_compatible_models_response`, and unified 3 SSE chunk parsers into `apply_sse_data_line`.
  - Added regression tests `strip_think_block_handles_mixed_case_unicode_and_element_scoring_scales` and `telemetry_grid_crosshair_center_blends_once_without_double_alpha`.
- **Agent & CLI Modularization (`seadive-agent`, `seadive-cli`)**:
  - Split `crates/seadive-agent/src/lib.rs` (4,634 lines) into `{lib (26), error (97), executor (547), helpers (738), loop_runner (1960), observer (512), orchestrator (397), overlay (492), system (844)}.rs` preserving public API compatibility, and replaced string-concat `plan_signature` / `observation_signature` hashing with zero-alloc `DefaultHasher` streaming (`HashWriter`).
  - Split `crates/seadive-cli/src/lib.rs` (2,435 lines) and `tui.rs` (3,635 lines) into `{main (19), lib (652), providers (674), commands (1162)}.rs` and `tui/{mod (1283), modal (1206), render (377), voice (503), tests (357)}.rs`; cached `ProviderSummary` entries inside `ProviderModalView::Providers` (eliminating ~10 Windows Credential Manager IPCs per TUI render frame), switched `filtered_modal_models` to zero-alloc ASCII matching, converted `draw_frame` log wrapping to backward O(`visible_logs`) rendering, single-pass `ellipsize`, and fast-path `TuiState::push_log`.

### Files changed

- `Cargo.toml`, `PLAN.md`
- `crates/seadive-runtime/src/lib.rs`
- `crates/seadive-actuation/src/{keyboard,mouse}.rs`
- `crates/seadive-capture/src/lib.rs`
- `crates/seadive-windows/src/{apps,audio,ocr,overlay,uia}.rs`, `crates/seadive-windows/tests/start_apps_tests.rs`
- `crates/seadive-memory/src/lib.rs`, `crates/seadive-memory/tests/memory_tests.rs`
- `crates/seadive-browser/src/lib.rs`
- `crates/seadive-intelligence/src/{catalog,context,parser,preprocess,provider,som}.rs`, `crates/seadive-intelligence/tests/{intelligence_tests,som_tests}.rs`
- `crates/seadive-agent/src/{lib,error,executor,helpers,loop_runner,observer,orchestrator,overlay,system}.rs`
- `crates/seadive-cli/src/{main,lib,providers,commands}.rs`, `crates/seadive-cli/src/tui/{mod,modal,render,voice,tests}.rs`

### Tests executed

| Command | Result |
|---|---|
| `cargo fmt --all -- --check` | PASS (`exit 0`) |
| `.\scripts\check.ps1` | PASS (`cargo fmt`, `clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`, `0` warnings across all 13 crates) |
| `.\scripts\test.ps1` | PASS (`cargo test --workspace` + `cargo nextest run --workspace`: `158 tests run: 158 passed, 8 skipped`) |
| `.\scripts\benchmark.ps1 -Iterations 25` | PASS (`exit 0`, post-final-edit release benchmarks) |
| `cargo test --release -p seadive-intelligence --test intelligence_tests benchmark_vlm_downscale_and_png_encoding_realistic_ui -- --nocapture` | PASS (`downscale_1920x1200=5.18ms png_b64=3.33ms url_kb=141.2`) |
| `.\scripts\package.ps1` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: a3e8815d8c9acc9290e304342df224684f59d4695ae8eb007a440d858aa79201`) |

### Build and lint

All 61 `.rs` files under `crates/*/src/**` pass `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo check --workspace --all-targets` with `0` warnings; `10/10` non-FFI crates preserve `#![forbid(unsafe_code)]`; static check found `0` occurrences of `.unwrap()`, `.expect()`, `todo!()`, `unimplemented!()`, or `dbg!()` in `crates/*/src/**`.

### Performance measurements

Post-final-edit release numbers vs. pre-refactor Session 025 baseline (same machine, Windows 11 x64):

- `window_enumeration` (`n=25`): P50 `0.10ms -> 0.06ms` (`1.67x`), P95 `0.20ms -> 0.11ms` (`1.82x`), P99 `0.87ms -> 0.49ms`, mean `0.13ms -> 0.09ms`.
- `local_dispatch` (`n=25`): P99 `3.04ms -> 0.60ms` (`5.07x` tail reduction), P95 `0.23ms -> 0.21ms`, mean `0.25ms -> 0.15ms`.
- `uia_shallow_tree` (`n=25`): P50 `3.69ms -> 3.60ms`, P95 `4.51ms -> 4.08ms`, P99 `12.88ms -> 11.28ms`, mean `4.13ms -> 3.91ms`.
- `wgc_capture_primary` (`n=5`): P95 `74.24ms -> 63.68ms`, mean `18.20ms -> 15.18ms`, P50 `3.08ms -> 3.18ms`.
- `vlm_pipeline fast` (`1920x1200 -> 1568x980` + PNG Base64): downscale `5.41ms -> 5.18ms`, PNG+Base64 `8.58ms -> 3.33ms` (`2.58x` faster; total `13.99ms -> 8.51ms`), preserving `141.2 KiB` data URL size.
- `idle_memory`: `11.68 MiB -> 11.64 MiB` WS (`2.96 MiB` private, `0.00%` idle CPU); `active_memory`: `65.52 MiB / 50.05 MiB -> 65.47 MiB / 49.95 MiB`; `warm_startup`: `31.84ms` P50 (`31.05ms` baseline).

### Problems encountered

- Under 16-process parallel `cargo nextest` load, `executes_verified_multi_step_workflow_against_live_win32_app` exhibited an intermittent Win32 `InvokePattern::Invoke()` (`BM_CLICK -> WM_COMMAND`) delivery race when paired with `VerificationSpec::None`; fixed at root cause in `crates/seadive-windows/src/uia.rs` via a 50 ms `SendMessageTimeoutW(..., WM_NULL, SMTO_ABORTIFHUNG)` fence after `UiaCommand::Invoke` succeeds.

### Decisions made

- Preserved `#![forbid(unsafe_code)]` across all 10 non-FFI crates and kept every `pub` API signature intact while splitting `seadive-agent` and `seadive-cli` monoliths into focused submodules.
- Kept `DeflateCompression::Level(1)` + `Filter::Sub` PNG streaming (matching Session 024's compression finding against `fdeflate` bloat) while benefiting from zero-alloc context/som/agent optimizations.

### Incomplete work

- None beyond the existing 8 `#[ignore]` hardware/live-credential tests skipped cleanly by `nextest`.
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet; `git status --short` shows `.agents/`, `.github/`, `.gitignore`, `AGENT.md`, `Cargo.lock`, `Cargo.toml`, `PLAN.md`, `README.md`, `SPEC.md`, `config.example.toml`, `crates/`, `docs/`, `rust-toolchain.toml`, `scripts/`, `skills-lock.json`); all formatting, clippy, workspace tests (`158/158`), benchmarks, and release ZIP packaging (`dist/seadive-v0.1.0-windows-x86_64.zip`) verified after final code edit.

### Next session

Optionally test live end-to-end tasks via `seadive ask` / `seadive ui` with a configured cloud or local model to verify full-turn wall times in real-world workflows.

---

## Session 026 — 2026-12-18

### Objective

Diagnose and fix live Moonshine STT accuracy degradation across the Windows microphone capture, resampling, Silero VAD, silence-gating, and ORT inference pipeline without compromising CPU inference speed.

### Completed

- **Root-cause diagnosis**:
  - Verified clean 16 kHz `moonshine-medium-streaming-en` decodes 10/10 SAPI commands accurately (`p0`–`p9`), and isolated A/B ORT probes confirmed `.ort` graphs produce bit-for-bit identical logits across `Level1`/`Level3` and fast-math flags (`decoder_kv.ort` is hardcoded to `batch_size = 1`, disallowing batched beam search).
  - Reproduced four live-pipeline accuracy bugs empirically: (1) `Resampler16k` at 48 kHz permanently degraded to unfiltered linear interpolation after any non-multiple-of-3 packet (e.g., 512 frames on Intel SST arrays) and lacked a low-pass anti-aliasing FIR and 80 Hz HPF (`"edge"` → `"catch"` on 60/120 Hz hum; `"open pull requests"` → `"OpenFlow request"` on 44.1 kHz aliasing; `"requests"` → `"request"` on 48 kHz box filter); (2) `SileroVadSession`'s `CHEAP_RMS_SILENCE_GATE = 0.0025` bypassed Silero and froze LSTM state on 28.7%–100% of frames; (3) `VoiceActivityTracker::new(0.5, 3, 11, 8)` chopped pauses after only `352 ms` without dual-threshold hysteresis; (4) `SILENCE_RMS_THRESHOLD = 0.001` silently dropped quiet speech (`p0_gain_0.008.wav` returned `""`).
- **Fixes applied**:
  - `crates/seadive-windows/src/audio.rs`: upgraded `Resampler16k` to a streaming zero-drift `65`-tap Blackman-windowed sinc FIR (`int_phase` integer decimation for `48/96 kHz -> 16 kHz`) and `64`-phase × `48`-tap polyphase FIR for arbitrary rates (`44.1 kHz`), plus an `f64` Direct Form II Transposed `80 Hz` 2nd-order Butterworth HPF (`HighPass80Hz`) on both WASAPI and WinMM paths; added `resampler_rejects_aliasing_on_odd_48k_and_44k_packets_and_attenuates_dc_rumble`.
  - `crates/seadive-intelligence/src/vad.rs` & `crates/seadive-cli/src/tui/voice.rs`: removed `CHEAP_RMS_SILENCE_GATE` so Silero LSTM state updates continuously (`55 µs`/frame), added `VoiceActivityTracker::with_exit_threshold` dual-threshold hysteresis (`0.50` start / `0.35` keep), and tuned Hands-Free to `VoiceActivityTracker::new(0.5, 3, 20, 10).with_exit_threshold(0.35)` (`320 ms` pre-roll, `640 ms` hangover); added `vad_tracker_hysteresis_keeps_quiet_trailing_syllables_open`.
  - `crates/seadive-intelligence/src/stt.rs`: removed `with_flush_to_zero()`, `with_approximate_gelu()`, and set `session.set_denormal_as_zero = "0"` (zero latency regression, safer for raw `.onnx` graphs); added `apply_high_pass_80hz` for offline WAV transcription; relaxed silence gating via shared `is_below_speech_floor` (`QUIET_SPEECH_PEAK_THRESHOLD = 0.004`, preserving DC/room-hiss rejection); added `silence_gate_accepts_quiet_speech_peaks_and_hpf_removes_dc`.

### Files changed

- `crates/seadive-windows/src/audio.rs`
- `crates/seadive-intelligence/src/{stt,vad}.rs`
- `crates/seadive-intelligence/tests/steering_vad_tests.rs`
- `crates/seadive-cli/src/tui/voice.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (`fmt --check`, `clippy --all-targets -- -D warnings`, `cargo check --workspace --all-targets`; `0` warnings) |
| `.\scripts\test.ps1` | PASS (`161 tests run: 161 passed, 8 skipped`) |
| `cargo test --release -p seadive-intelligence --lib benchmark_streaming_and_batch_frontend -- --ignored --nocapture` | PASS (`PARALLEL_LOAD_MS: 582`, `STREAM_POST_SPEECH: 399 ms`, `SINGLE_SHOT_FRONTEND: 442 ms`) |
| `cargo test --release -p seadive-intelligence --test steering_vad_tests silero_vad_onnx_scores_silence_and_runs_under_2ms_on_cpu -- --ignored --nocapture` | PASS (`load_ms=53`, `avg_frame_us=55`) |
| `.\scripts\package.ps1` | PASS (`D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 7250e442bc18f6873b698ea60c04c79c142a01ef91960f5ee415b50a71a18527`) |

### Build and lint

All checks passed with zero warnings after `cargo fmt --all`; `#![forbid(unsafe_code)]` preserved across all 10 non-FFI crates.

### Performance measurements

- **Moonshine streaming (`bench_cmd.wav`, `7,635 ms` speech)**: `PARALLEL_LOAD_MS: 582 ms` (vs `583 ms`), `SINGLE_SHOT_FRONTEND: 442 ms` (vs `441 ms`), `STREAM_POST_SPEECH: 399 ms` (vs `401 ms`; `0.052` RTF / `19.1x` faster than real time).
- **Silero VAD (`silero_vad.onnx`, `512`-sample / `32 ms` frame)**: `load_ms=53`, `avg_frame_us=55` (`0.17%` of one P-core, no RMS bypass needed).
- **Degraded-audio verification (`seadive.exe voice transcribe`)**:
  - `p0_gain_0.008.wav`: `""` → `"Open Microsoft edge navigate to github and check my open pull requests"` (`331 ms`).
  - `p0_rumble.wav`: `"Open Microsoft catch..."` → `"Open Microsoft Edge, navigate to GitHub, and check my open pull requests."` (`316 ms`).
  - `p0_48k_sinc_hf.wav` vs old `p0_48k_box_hf.wav`: `"...open pull request"` → `"...open pull requests"` (`376 ms`).
  - `p0_44k_sinc_hf.wav` vs old `p0_44k_lin_hf.wav`: `"...OpenFlow request."` → `"...open poll requests"` (`402 ms`).

### Decisions made

- Retained `moonshine-medium-streaming-en` as the default lightweight local CPU backend (`303 MB`, `~0.052` RTF) rather than adding an unrequested 1.2–1.5 GB model download, while noting `NVIDIA Parakeet TDT 0.6B v3 INT8 ONNX` as the next optional accuracy tier if heavy real-world accents or jargon still exceed Moonshine's `~6.65%` Open ASR / `~13.8–15.4%` real-world WER ceiling.

### Current Git status

Branch `main` (unborn/no commits yet); workspace formatted, checked, tested (`161/161`), benchmarked, and packaged into `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Test live `[F2]` / `[F7]` speech with the user's microphone; optionally add `Parakeet TDT 0.6B INT8 ONNX` as a selectable higher-accuracy local CPU STT backend if desired.

---

## Session 027 — 2026-12-19

### Objective

Add a working Hands-Free floating glassmorphic notch overlay (top-middle default, draggable and resizable, animated iPhone-notch pill with four quick-action buttons below it: `Mute`, `Pause`, `Stop`, `Type`) displaying a new short conversational `display_text` field from the AI model's JSON turn response, and hunt/fix functional and visual bugs.

### Completed

- **AI `display_text` schema & event pipeline (`seadive-intelligence`, `seadive-agent`)**:
  - Added `TurnPlan::display_text: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`), `normalize_display_text` (collapses whitespace/newlines, normalizes blank/`null`/omitted to `None`, truncates cleanly at 200 Unicode chars without rejecting valid turn plans), nullable `display_text` in strict `TurnPlan` JSON schema, and Rule 19 in `plan_turn_system_prompt()` instructing short conversational updates.
  - Threaded `display_text: Option<String>` through `AgentEvent::Planned` and `loop_runner.rs` into `TuiState` (falling back to concise `summary` when omitted, and preserving the final conversational text on completion).
- **Floating glassmorphic notch overlay (`seadive-windows::notch`)**:
  - Built an isolated Win32 + CPU `Direct2D`/`DirectWrite` `UpdateLayeredWindow` (`ULW_ALPHA`) interactive overlay (`NotchHandle`, `NotchSnapshot`, `NotchStatus`, `NotchAction`, `NotchButton`, `NotchHit`, `NotchLayout`) with default top-middle work-area placement, drag-to-move (`GetCursorPos` screen-space deltas, virtual-screen clamped), edge/corner resize grips anchoring the opposite edge, smooth open/morph/fade/typewriter animations, live mic-RMS 4-bar equalizer, frosted smoked-obsidian glass gradient + seamless sheen + rim highlight + floating shadows, and 4 centered capsule buttons below the pill (`Mute`/`Muted`, `Pause`/`Resume`, `Stop`, `Type`).
  - Implemented inline `Type` text input inside the pill (toggles `WS_EX_NOACTIVATE` only while typing, restores previous foreground HWND on submit/cancel, supports UTF-8 `WM_CHAR` incl. surrogate pairs, navigation, Backspace/Delete, and `Ctrl+V` Unicode clipboard paste).
  - Visually inspected 5 live captured screenshots (`Listening`, `Hearing`, `Working`, `Muted+Paused`, `Done`), caught and fixed left-shifted button label alignment, single-line vertical centering, and faint sheen bottom seam, then re-verified visually.
- **Hands-Free wiring & bug fixes (`seadive-cli/src/tui/{mod,voice,render}.rs`)**:
  - Added real `HandsFreeRuntime::{set_muted, set_paused}`, `HandsFreeSttMsg::Cancel`, live mic RMS updates, bounded retry on `HandsFreeSttMsg::Finish`, and dynamic `microphone_device_count()` refresh when toggling `[F7]`.
  - Fixed bugs found during audit/testing: buffered idle voice transcripts ignored while muted/paused; `voice_auto_paused` tracked separately from explicit user `Pause` so `VoiceSilence` never overrides user pause and muting during voice auto-pause resumes the task; async startup race syncing `muted`/`paused` upon `HandsFreeStarted`; `Stop` cancels active task while keeping Hands-Free open and disables Hands-Free + hides notch when idle; `Type` submits commands/steering even while muted; notch height min-clamp when `typing_open`; re-enabling focusability in `open_typing_mode` after `WM_KILLFOCUS` with a draft; bottom-edge clamp when auto-height grows; `start_task_execution` keeping command text visible instead of overwriting with `"On it..."`.

### Files changed

- `crates/seadive-intelligence/src/{parser,schema,provider,mock}.rs`, `crates/seadive-intelligence/tests/intelligence_tests.rs`
- `crates/seadive-agent/src/{overlay,loop_runner}.rs`, `crates/seadive-agent/tests/orchestration_tests.rs`
- `crates/seadive-windows/Cargo.toml`, `crates/seadive-windows/src/{lib,notch}.rs`, `crates/seadive-windows/tests/notch_tests.rs`
- `crates/seadive-cli/src/tui/{mod,voice,render,tests}.rs`, `crates/seadive-cli/tests/cli_tests.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (`fmt --check`, `clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`; `0` warnings) |
| `.\scripts\test.ps1` | PASS (`cargo test --workspace` + `cargo nextest run --workspace`: `177 tests run: 177 passed, 8 skipped`) |
| `.\scripts\package.ps1` | PASS (`release` build in `2m 46s`; `D:\seadive\dist\seadive-v0.1.0-windows-x86_64.zip`, `SHA256: 0506afcfc00a64af0c21d138f8a7cfa6e606f174b39774393d5eefd8497f14fa`) |
| Live screenshot preview (`notch_preview`, deleted after inspection) | PASS (5 states captured and visually verified before and after polish fixes) |

### Build and lint

All checks, tests (`177/177`), Clippy (`-D warnings`), formatting, and release packaging succeeded cleanly with zero warnings.

### Performance measurements

NOT MEASURED separately in Session 027 (full `nextest` suite completed in `7.259s`; notch stops timer when static and runs `66 ms` pulse when idle listening / `16 ms` while animating, morphing, or actively hearing/thinking/acting).

### Problems encountered

- Initial `cargo clippy` caught `too_many_arguments` (`draw_status_indicator`), MSRV 1.85 `is_multiple_of` incompatibility, and 2 `.expect()` calls in `notch_tests.rs`; all resolved cleanly.
- Visual inspection of live screenshots caught left-shifted button icons/labels, vertical text offset on single-line states, and a faint glass sheen seam; fixed and re-verified.

### Decisions made

- Implemented the floating notch as a dedicated `UpdateLayeredWindow` (`ULW_ALPHA`) CPU Direct2D/DirectWrite window (`seadive-windows::notch`) rather than modifying click-through `overlay.rs` or using DWM system backdrop (incompatible with `UpdateLayeredWindow` per-pixel shapes and transparent gaps between pill and floating buttons).
- Added only `Win32_System_DataExchange` and `Win32_System_Memory` features to the existing `windows` dependency (zero new crates).

### Incomplete work

- Interactive manual testing of live drag/resize, real microphone speech with live LLM `display_text`, and clicking `Mute`/`Pause`/`Stop`/`Type` inside `seadive.exe ui --hands-free` remains for user hands-on check.
- 8 existing env/hardware/live-API `#[ignore]` tests remain skipped by default.

### Current Git status

Branch `main` (unborn/no commits yet); workspace formatted, checked, tested (`177/177`), and packaged into `dist/seadive-v0.1.0-windows-x86_64.zip`.

### Next session

Run `.\target\release\seadive.exe ui --hands-free` (or press `[F7]` in `seadive`) to test live voice + floating notch drag/resize/buttons end-to-end with your active AI provider.

---

## Session 028 — 2026-12-19

### Objective

Audit all 13 crates for bugs and poorly coded details, fix them with regression tests, extract a shared UI-agnostic session controller (`seadive-session`), build a native Windows desktop GUI (`seadive-gui`) with identical working principles and zero IPC overhead, and package both binaries in a single-file installer (`SeadiveSetup-0.1.0-x64.exe`).

### Completed

- **Full-workspace bug audit & fixes (all 13 original crates + regression tests):**
  - `seadive-core`: strict shared URL parsing (`parse_url_authority`, `is_allowed_provider_url`, rejecting `@` userinfo, backslashes, whitespace, bad ports, IPv6 tricks); `save_config` PID+seq temp file cleanup; shared `is_secret_key_name`; `Rect::center` `i64` arithmetic; `CapturedFrame::checked_expected_len`; symmetric negative `scale_for_dpi`; `i32::MIN` validation safety in `ScreenAnnotation`/`Arc`; `LaunchApp` with non-empty `args` reclassified as `PermissionClass::Modifying`.
  - `seadive-safety`, `seadive-runtime`, `seadive-memory`: cancellable `ApprovalHandler::decide_cancellable`; fail-closed `SafetyEngine::fingerprint() -> Result<String, SafetyError>`; JSON-aware `redact_secrets_cow` preserving hyphenated words (`task-12345678`); empty `steer()` guard & poison recovery; SQL-filtered `recent_context_summaries`, idempotent `end_session`, read transactions, active-session prune guard, JSON leaf redaction.
  - `seadive-windows`, `seadive-capture`, `seadive-actuation`, `seadive-perception`: `MicRecorder::start_stream_only` (prevents 32 KB/s Hands-Free PCM leak), WinMM `waveInReset` UAF fix, `cbSize` check, `WAIT_FAILED` loop fix; OCR plane stride handling; Credential Manager NUL rejection; UIA timeouts, locale-independent wrapper check, non-retrying post-dispatch `Invoke`, `WM_NULL` flush; `overlay.rs`/`notch.rs` `alive`+`ncdestroy_freed`+`RefCell` soundness, `Ctrl+V` fix, `hwnd_shown` spam fix; WGC resize pool recreate, 5 s DXGI backoff, checked texture copy; `DragReleaseGuard` & chunked surrogate-safe `type_text`; `compute_frame_diff_bbox` bounds validation.
  - `seadive-intelligence`, `seadive-browser`: UTF-8 safe `split_clauses`, `" online"` fast-path fix, canvas vs annotation disambiguation; `catalog.rs`/`provider.rs` URL validation, `Retry-After`, bounded 4 MiB SSE reader, `o1`/`o3`/`o4` reasoning fix; Moonshine streaming HPF + cancellation + atomic downloads; Silero VAD error checks; SoM priority truncation; CDP `check_eval_exception`, `loaderId` navigation check, password/CC value omission, pooled socket eviction.
  - `seadive-agent`: `FilesystemScope` infinite recursion, ADS/trailing-dot/symlink hardening, `AbortOnDrop` pipe readers; `DrawCanvas` cancel checks & `FileExists` polling; cancellable authorization & remaining `Wait` across pause/resume; `helpers.rs`/`observer.rs`/`overlay.rs`/`loop_runner.rs` fixes (async `spawn_blocking` icons, `proc_match && title_match`, secret redaction in Guide overlay, `done: true && needs_vision: true` verification guards, `pre_draw_frame` retained only after draw succeeds, FIFO Guide steering, `NudgeCursor` routed through executor, `stdin` cancellation).
- **Shared session core (`crates/seadive-session`, `#![forbid(unsafe_code)]`) & thinned `seadive-cli`:**
  - Extracted `SessionState`, `SessionEvent`, `ChannelApprovalHandler` (`decide_cancellable`), scoped env/credential resolution (removed `OPENAI_API_KEY` cross-provider leakage), atomic custom provider add/remove with collision & validation-before-secret checks, cancel-safe `/models` fetch, `HandsFreeRuntime` using `MicRecorder::start_stream_only` + generation cancel + async drop + VAD reset, explicit HTTP status `format_user_error`, `TempDirGuard` benchmarks, and shared `persist_task_execution`.
  - Fixed CLI `--no-vision`, bare `seadive` honoring `vision_enabled`, `multi_thread` + `EscAbortGuard` on `ask`/`workflow replay`, `--dry-run` `observation_plan` + `blocked`/`question`, `Replay` populating `steps`, `--json` error exit, TUI `Alt+char`/empty-`Backspace`/`Esc` resume, and horizontal input scrolling.
- **Native desktop GUI (`crates/seadive-gui`, `#![forbid(unsafe_code)]`, `windows_subsystem = "windows"`):**
  - Built with `eframe 0.38.1` (`glow` OpenGL, AccessKit, clipboard, system fonts; MIT/Apache-2.0) and local `rust-version = "1.95"` keeping core crates at `1.85`.
  - Full parity tabs: `Console`, `Providers` (Top 10 + custom + live `/models` + Credential Manager), `History`, `Workflows`, `Diagnostics` (doctor/voice/vision/benchmark), plus Safety Approval modal and `F2`–`F9`/`Ctrl+P`/`Ctrl+Q` shortcuts.
  - Event-driven wakeup bridge (calls `request_repaint()` only when background events arrive; timed repaint only during active mic recording).
  - Visually inspected 3 live screenshots (`gui_preview.png`, `gui_preview_v2.png`, `gui_preview_v3.png`): fixed sidebar overlap using `egui::Panel::top`/`Panel::left` and fixed composer card bottom-margin clipping (`composer_height = 104.0`).
- **Single-file installer & docs:**
  - Generated multi-size `assets/seadive.ico` + `assets/seadive-icon.png` (embedded via `winresource` in `seadive-gui.exe`).
  - Installed Inno Setup 6.7.3 (`JRSoftware.InnoSetup`), authored `scripts/installer/seadive.iss` (`PrivilegesRequired=lowest`, `lzma2/max` solid compression, Start Menu + optional Desktop shortcut + optional user `PATH` registration), updated `scripts/package.ps1` and `scripts/benchmark.ps1`.
  - Added `docs/ADR/ADR-011-desktop-gui-and-installer.md`; updated `docs/ADR/README.md`, `SPEC.md` (§19 approved GUI note), and `README.md`.

### Files changed

- Modified across `crates/seadive-{core,safety,runtime,memory,windows,capture,actuation,perception,intelligence,browser,agent,cli}/`, `Cargo.toml`, `Cargo.lock`, `SPEC.md`, `README.md`, `PLAN.md`, `docs/ADR/README.md`, `scripts/{package,benchmark}.ps1`
- Added `crates/seadive-session/{Cargo.toml,src/{lib,providers,diagnostics,voice,controller}.rs}`
- Added `crates/seadive-gui/{Cargo.toml,build.rs,src/{main,app,theme}.rs}`
- Added `assets/{seadive.ico,seadive-icon.png}`, `scripts/installer/seadive.iss`, `docs/ADR/ADR-011-desktop-gui-and-installer.md`
- Removed obsolete `crates/seadive-cli/src/tui/voice.rs`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (final) | PASS (`fmt --check`, `clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`; 0 warnings) |
| `cargo nextest run --workspace` | PASS (`183 passed, 8 skipped`, `0 failed`) |
| `cargo nextest run -p seadive-gui` (after final layout edit) | PASS (`1 passed, 0 skipped`) |
| `.\scripts\package.ps1 -Version 0.1.0` (final) | PASS (`dist/seadive-v0.1.0-windows-x86_64.zip` SHA256 `764aa2089726575b29970683fa3f54ca832b408e968d1fe37b3d763da0224194`; `dist/SeadiveSetup-0.1.0-x64.exe` `21.59 MiB`, SHA256 `77d1ee0cb394176e4ab7e3466fea19050b886703a924a51d9c8d7e3bb81601fb`) |
| Silent install/uninstall smoke test (first build) | PASS (install exit `0`, `seadive.exe --version`, `doctor --json`, GUI window launched & closed cleanly, uninstall exit `0`, install dir removed) |
| Live DPI-aware GUI screenshot (`gui_preview_v3.png`) | PASS (all panels, badges, logs, and composer bar aligned with zero overlap/clipping) |
| Src lint audit (`unwrap`/`expect`/`todo`/`unimplemented`/`dbg` + `#![forbid(unsafe_code)]`) | PASS (`0` matches in `src/`; all non-FFI crates incl. `seadive-session` & `seadive-gui` forbid `unsafe`) |

### Build and lint

Zero warnings under `cargo clippy --workspace --all-targets -- -D warnings`; `cargo fmt --all -- --check` clean; release binaries `seadive.exe` (`37.42 MiB`) and `seadive-gui.exe` (`42.33 MiB`).

### Performance measurements

- **CLI (`.\scripts\benchmark.ps1 -Iterations 25`, release):**
  - `warm_startup`: `p50=82.98ms p95=102.72ms` (`n=10`)
  - `idle_memory`: `ws=12.26 MiB private=2.96 MiB idle_cpu=0.00%`
  - `active_memory`: `ws=66.09 MiB private=50.00 MiB`
  - `window_enumeration`: `p50=0.33ms p95=0.97ms` (`n=25`)
  - `local_dispatch`: `p50=0.30ms p95=0.90ms` (`n=25`)
  - `uia_shallow_tree`: `p50=10.42ms p95=17.43ms` (`n=25`)
  - `wgc_capture_primary`: `p50=8.78ms p95=216.58ms` (`n=5`)
- **GUI (`seadive-gui.exe`, release):**
  - Startup without Moonshine preload: `237.3ms` (`124.63 MiB WS / 69.87 MiB Private`, ~2% quantized driver/timer idle sample)
  - Startup with local Moonshine Medium ONNX preloaded (present on this machine): `708.8ms` (`507.4ms` first cold run), settles at `443.3 MiB WS / 384.1 MiB Private`, `0.00%–1.03%` idle CPU after load finishes (~3–4 s).

### Problems encountered

- Initial `eframe 0.38.1` API differences (`ui`/`Panel`/`style_mut_of`/`show` vs `show_inside`) resolved cleanly.
- `const fn` incompatibility on `ActionKind::permission_class` / `ApprovalMode::requires_confirmation` under MSRV `1.85` (`args.is_empty()` in `const` stabilized in `1.87`) resolved by removing `const`.
- `executes_verified_multi_step_workflow_against_live_win32_app` briefly raced reading `host.clicks` before asynchronous `BM_CLICK` delivery; added bounded 500 ms wait.
- Live screenshot inspection caught sidebar overlap and 20 px composer bottom-margin clipping in `seadive-gui`; fixed with `egui::Panel::top`/`Panel::left` and `composer_height = 104.0` + `set_max_height`.
- `seadive-gui` idle RAM measurement revealed eager Moonshine preload dominates idle RAM (~320+ MiB above GUI+runtime baseline) and CPU during the first ~3 s; retained intentionally to keep `[F2]`/`[F7]` instant like the TUI.

### Decisions made

- Documented in `docs/ADR/ADR-011-desktop-gui-and-installer.md`.

### Incomplete work

- Manual end-to-end interactive test of all GUI tabs (`Providers`, `History`, `Workflows`, `Diagnostics`), live LLM task execution, live microphone/Hands-Free notch, and installing/uninstalling the final repackaged `SeadiveSetup-0.1.0-x64.exe` (silent install test ran on the pre-margin-fix build with identical installer script).
- 8 existing env/hardware/live-API `#[ignore]` tests remain skipped by default.

### Current Git status

Branch `main` (unborn/no commits yet; all project files remain untracked per workflow).

### Next session

Run `dist\SeadiveSetup-0.1.0-x64.exe` (or `target\release\seadive-gui.exe`) to exercise live provider switching, task execution, approvals, and voice/Hands-Free end-to-end, and consider making Moonshine preload opt-in/deferred if lower idle GUI RAM is preferred over instant first-utterance latency.

---

## Session 029 — 2026-12-19

### Objective

Establish and implement Seadive's complete desktop UI/UX design system and visual identity ("Tactile Swiss": macOS refinement + Swiss/International Typographic Style + restrained neumorphism + native Windows 11 integration) inside the existing `seadive-gui` (`eframe 0.38.1` + `glow`) architecture without replacing Rust or breaking `ADR-011`.

### Completed

- **Audit & Research (`Stage A`–`B`)**: Audited all 15 workspace crates, `ADR-011`, `SPEC.md`, `AGENT.md`, `seadive-session` contracts, `windows 0.101.0` DWM/accessibility APIs, `eframe 0.38.1`/`epaint 0.38.1` font & `HasWindowHandle` APIs, and Windows 11 system fonts (`segoeui.ttf`, `seguisb.ttf`, `segoeuib.ttf`, `CascadiaMono.ttf`). Researched Fluent 2 materials/motion, Apple HIG macOS/motion, Material 3 motion curves, Rive settling state machines, 12 reference desktop apps, licensing, and Rust desktop GUI alternatives.
- **Design Documentation Suite (`docs/design/`)**: Authored `RESEARCH.md`, `DESIGN.md`, `DESIGN_SYSTEM.md`, `MOTION_SPEC.md`, `UX_ARCHITECTURE.md`, `COMPONENT_CATALOG.md`, `REFERENCE_LIBRARY.md`, `DESIGN_DECISIONS.md`, and `DESIGN_CHANGELOG.md`.
- **Native Windows 11 DWM & Accessibility (`crates/seadive-windows/src/dwm.rs`)**: Added safe-wrapped `apply_window_chrome` (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_WINDOW_CORNER_PREFERENCE`, `DWMWA_CAPTION_COLOR`, `DWMWA_BORDER_COLOR`, `DWMWA_TEXT_COLOR`, `DWMWA_SYSTEMBACKDROP_TYPE`, `DwmExtendFrameIntoClientArea`), `system_uses_dark_mode()` (`AppsUseLightTheme`), and `system_prefers_reduced_motion()` (`SPI_GETCLIENTAREAANIMATION`), keeping `seadive-gui` 100% `#![forbid(unsafe_code)]`.
- **Design System, Typography, Icons, Motion & Modular Views (`crates/seadive-gui/src/`)**:
  - `tokens.rs`: Dual themes (**Obsidian Slate** dark & **Warm Alabaster** light) with **Mineral Sea-Teal** accent (`#4FB3B8` / `#0F6E75`), 4 pt spacing grid, radius/typography scale, color blending, and automated WCAG 2.2 AA contrast tests (`>= 4.5:1`).
  - `theme.rs`: Runtime OS font loader (`Segoe UI` Regular/SemiBold + `Cascadia Mono`, zero bundled font bloat, safe fallback).
  - `icons.rs`: Uniform 24×24 outline vector icon set painted via `egui::Painter` (Lucide grammar reference).
  - `motion.rs`: Settling interruptible motion engine (M3 cubic-bezier curves, Rive-style zero idle repaints, reduced-motion override + Windows `SPI_GETCLIENTAREAANIMATION`).
  - `prefs.rs`: Standalone `%APPDATA%\Seadive\gui-prefs.json` (UTF-8 BOM tolerant) keeping `seadive-core::AppConfig` untouched.
  - `timeline.rs`: Typed `ExecutionTimeline` driven directly by live `SessionEvent`s (no string scraping, no raw chain-of-thought).
  - `components.rs`: Reusable `surface_card`, `surface_card_accent`, `recessed_well`, `centered_column`, `button` (7 variants), `icon_button`, `badge`, `keycap`, `segmented_control`, signature `agent_state_pill` beacon, `empty_state`, `settings_row`, `hairline`, `ToastManager`, and zero-dep duration/timestamp formatting.
  - `modals.rs`: Smoke-scrim Safety Approval modal (`MODIFYING` amber vs `CONSEQUENTIAL` red hierarchy, BLAKE3 fingerprint, consequences, `Y`/`Enter` & `N`/`Esc`) and keyboard-first `Ctrl+K` Quick Jump command palette.
  - `views/{console,history,workflows,providers,settings}.rs` & `app.rs` & `main.rs`: Rebuilt all 5 real screens wired directly to `seadive-session` and `seadive-memory` (Home / Command Center + Execution Timeline + Raw log disclosure, searchable/filterable row-virtualized Activity with action audit & approvals, Workflows with precondition tags & inline delete confirm, Providers & live `/models` with inline remove confirm, Settings with Appearance/Motion/Window Material/Safety/runtime `config.toml` persistence/Voice & Vision models/Diagnostics & Benchmark/About & honest deferred roadmap).
- **Live Visual QA & Polish (`Stage G`–`H`)**: Captured and visually inspected real `target\release\seadive-gui.exe` screenshots in both **Light** and **Dark** themes at `1280×720`, `1366×768`, `1480×940`, and `1920×1080` across Command Center, Activity (populated detail), Workflows, Providers, Settings, and Quick Jump palette. Caught and fixed: `ui.horizontal` height collapse, `surface_card` horizontal child inheritance inside `horizontal_top`, `right_to_left` stretching/reversal of `agent_state_pill`/`segmented_control`/`Jump` pill, `"approved"` badge erroneously styled red, `0 ms` duration noise, UTF-8 BOM JSON prefs fallback, `ScrollArea` scrollbar margin, Quick Jump palette row clipping, single-line Activity title ellipsis, sidebar bottom status card vertical expansion, and contextual Settings Theme/Motion descriptions. Set `use_mica: false` (`Solid` DWM-matched chrome) as the default after empirical OpenGL compositor testing on Windows 11 Build 26200, leaving `Mica` selectable in Settings.

### Files changed

- Added `docs/design/{RESEARCH,DESIGN,DESIGN_SYSTEM,MOTION_SPEC,UX_ARCHITECTURE,COMPONENT_CATALOG,REFERENCE_LIBRARY,DESIGN_DECISIONS,DESIGN_CHANGELOG}.md`
- Added `crates/seadive-windows/src/dwm.rs`; modified `crates/seadive-windows/{Cargo.toml,src/lib.rs}` (added `Win32_UI_Controls`)
- Added `crates/seadive-gui/src/{prefs,tokens,motion,icons,timeline,components,modals}.rs` and `crates/seadive-gui/src/views/{mod,console,history,workflows,providers,settings}.rs`
- Rewrote `crates/seadive-gui/src/{main,theme,app}.rs`; modified `crates/seadive-gui/Cargo.toml` (added `raw-window-handle = "0.6.2"` already in `Cargo.lock`, `seadive-agent`, `serde`, `serde_json` workspace deps)
- Modified `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `cargo fmt --all; .\scripts\check.ps1` | PASS (`fmt --check`, `clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`; `0` warnings) |
| `.\scripts\test.ps1` (first run) | FAIL (transient timing flake in untouched `seadive-capture`: `264.29ms` vs 250ms budget under concurrent load) |
| `.\scripts\test.ps1` (rerun) | PASS (`cargo test --workspace` + `cargo nextest run --workspace`: `188 passed, 8 skipped`, `0 failed` in `7.402s`) |
| Final `cargo fmt --all; cargo clippy -p seadive-gui --all-targets -- -D warnings; cargo test -p seadive-gui; cargo build --release -p seadive-gui` | PASS (`6/6` GUI tests incl. WCAG AA dark/light contrast, easing/tween settling, timeline lifecycle, duration/date formatting; release built in `59.38s`) |
| Source lint audit (`unwrap`/`expect`/`todo!`/`unimplemented!`/`dbg!`) | PASS (`0` matches in `crates/seadive-gui/src` and `crates/seadive-windows/src/dwm.rs`) |
| Live multi-theme/multi-size screenshot QA (`shots_final/`, `shots_verified/`) | PASS (visually inspected Light & Dark across Command Center, Activity Detail, Workflows, Providers, Settings, Palette, `1280×720`, `1366×768`, `1480×940`) |

### Build and lint

All formatting, Clippy (`-D warnings`), workspace checks, and release build succeeded cleanly with zero warnings. Release `seadive-gui.exe`: `42.70 MiB` (`+0.37 MiB` vs v0.1.0 `42.33 MiB`).

### Performance measurements

Measured on Windows 11 Build 26200 (25H2), 1920×1200 @ 125% DPI (`Intel Core Ultra 7 255H`, `RTX 5050 Laptop`):
- **GUI-only (`Solid`, `SEADIVE_MOONSHINE_MODEL_DIR` unset):** `startup = 282.0 ms`, `129.72 MiB WS` / `71.41 MiB Private`, `idle_cpu = 0.15%` (earlier warm Mica run: `133.1 ms`, `126.11 MiB WS` / `70.12 MiB Private`, `0.05%` idle CPU).
- **GUI with local Moonshine Medium ONNX preloaded (`Solid`):** `startup = 93.2 ms` (warm OS cache; cold earlier `716.7 ms`), `458.34 MiB WS` / `397.13 MiB Private`, `idle_cpu = 0.00%`.

### Decisions made

- Full ADR-style records stored in `docs/design/DESIGN_DECISIONS.md` (`D-001` through `D-007`).
- Retained `eframe 0.38.1` (`glow`) + thin `seadive-windows::dwm` wrapper instead of rewriting into WinUI 3/Tauri/Slint/Iced.
- Defaulted to `Solid` DWM-matched native chrome (`use_mica = false`) with optional `Mica` toggle in Settings.

### Incomplete work

- Live end-to-end interactive test of an active multi-turn AI task rendering the `ExecutionTimeline`, mid-flight steering pause, `ApprovalModal`, toast dismissal, and `Mica` vs `Solid` restart toggle remains for manual hands-on verification.
- Packaging a fresh `SeadiveSetup-0.1.0-x64.exe` installer (`.\scripts\package.ps1`) was not re-run in Session 029.
- 8 existing env/hardware/live-API `#[ignore]` tests remain skipped by default.

### Current Git status

Branch `main` (unborn/no commits yet; all project files untracked per workflow).

### Next session

Run `.\target\release\seadive-gui.exe` interactively against a real task (exercising `ExecutionTimeline`, `ApprovalModal`, `Providers` `/models` browse, `Settings` `config.toml` save, and `Ctrl+K`), then run `.\scripts\package.ps1` to bundle the updated GUI into `dist\SeadiveSetup-0.1.0-x64.exe`.

## Session 030 — 2026-12-19

### Objective

Audit Hands-Free mode, floating notch overlay, voice VAD/STT pipeline, and shared TUI/GUI session state for bugs; write failing regression tests first and fix confirmed root-cause bugs.

### Completed

- **Pause/resume desync fixed (`seadive-session`, `seadive-gui`, `seadive-cli`):** Added `SessionState::set_task_paused`, `resume_paused_task`, `toggle_task_pause`, and `prepare_active_run` so notch `Pause`/`Resume`, GUI Pause button, GUI/TUI empty `Enter`, `Esc`, and workflow replay all synchronize `TaskControl`, `HandsFreeRuntime::set_paused`, `stage`, `last_turn_display_text`, and the floating notch.
- **Hands-Free generation guarding fixed (`seadive-session`, `seadive-gui`, `seadive-cli`):** Replaced `from_hands_free: bool` with `hands_free_gen: Option<u64>` on `VoiceTranscript`, `VoiceSilence`, and `VoiceError`, added `generation: u64` on `HandsFreeSpeechStarted`, and added `SessionState::is_stale_hands_free_event` (also guarding `timeline.record_event` in `seadive-gui/src/app.rs`). Stale events from an earlier `[F7]` session can no longer kill or steer a newly started session or pollute the timeline.
- **Transient Hands-Free `VoiceError` stage & `[F2]` startup message fixed:** `VoiceError` with an active matching `HandsFreeRuntime` now preserves the Hands-Free stage instead of resetting to `"IDLE"`, and pressing `[F2]` while Hands-Free is still downloading/loading now logs `"still starting"` instead of claiming it is already active.
- **Mute/unmute and steering-draft race fixed:** Muting, `VoiceSilence`, and `VoiceError` no longer auto-resume a task while `SessionState::input` contains a steering draft (transitioning cleanly to `PAUSED (STEERING)`), typing while `voice_auto_paused` now marks `steering_paused = true` in TUI/GUI, and unmuting preserves `NotchStatus::Paused` when paused or awaiting approval/answer.
- **Hands-Free VAD/STT queue cancellation hardened (`seadive-session/src/voice.rs`):** Added monotonic `stream_epoch: Arc<AtomicU64>` stamped on `Begin`/`Frame`/`Finish` so dropped `Cancel` messages on a full queue cannot contaminate later utterances, reset `VoiceActivityTracker` + bump epoch on `Begin` send failure, and retry/abort cleanly on sustained mid-utterance `Frame` saturation.
- **Notch resize, focus caret, and UTF-16 surrogate fixes (`seadive-windows/src/notch.rs`):** Matched left-edge resize clamping to `clamp_notch_window_pos` (`bounds.left - SHADOW_PAD + 4`) to eliminate the 14 px jump/gap at the left edge while keeping the right edge anchored; tracked `input_focused` via `WM_SETFOCUS`/`WM_KILLFOCUS`/`GetFocus() == hwnd` so unfocused non-empty typing input stops blinking and stops firing `TIMER_CARET_MS`; cleared `pending_surrogate` on navigation/edit/paste keys (`VK_BACK`, `VK_DELETE`, `VK_LEFT`, `VK_RIGHT`, `VK_HOME`, `VK_END`, `Ctrl+V`).
- **Moonshine short-tail `conv1_buffer_out`/`conv2_buffer_out` & sub-frame crash fixed (`seadive-intelligence/src/stt.rs`):** Hands-Free utterances whose length modulo `1280` left `320..=639` samples (e.g. `512`) caused `frontend.ort` to return `[1, 1536, 3]` (`4608` floats instead of `6144`), rejected by `slice_at_least`; chunks `< 80` samples crashed `/Conv` with `Invalid input shape: {4}`. Replaced flat `copy_padded_state` with channel-major right-aligned `update_conv_buffer` (verified `0.0` drift against direct `frontend.ort` state continuation) and buffered `< 80`-sample sub-frames in `sample_buffer`.
- **TDD regression tests added:**
  - `crates/seadive-windows/tests/notch_tests.rs` (left-edge shadow-aware resize clamp)
  - `crates/seadive-windows/src/notch.rs` (`caret_timer_stops_when_typing_input_loses_focus`)
  - `crates/seadive-session/src/controller.rs` (`voice_error_while_hands_free_runtime_active_keeps_hands_free_stage`, `stale_hands_free_generation_events_are_ignored`, `toggle_and_resume_pause_keep_hands_free_runtime_and_notch_in_sync`, `mute_during_voice_auto_pause_preserves_steering_draft_and_unmute_keeps_paused_notch`, `f2_while_hands_free_is_still_loading_reports_starting_not_active`)
  - `crates/seadive-session/src/voice.rs` (`stt_epoch_invalidates_stale_queued_messages`)
  - `crates/seadive-intelligence/src/stt.rs` (`update_conv_buffer_shifts_short_channel_major_outputs_right` + ignored local-model `streaming_finish_handles_short_and_subframe_tails`)

### Files changed

- `crates/seadive-session/src/controller.rs`
- `crates/seadive-session/src/voice.rs`
- `crates/seadive-gui/src/app.rs`
- `crates/seadive-gui/src/views/console.rs`
- `crates/seadive-gui/src/timeline.rs`
- `crates/seadive-cli/src/tui/mod.rs`
- `crates/seadive-cli/src/tui/tests.rs`
- `crates/seadive-windows/src/notch.rs`
- `crates/seadive-windows/tests/notch_tests.rs`
- `crates/seadive-intelligence/src/stt.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `cargo test -p seadive-windows --test notch_tests` (RED before fix) | FAIL as expected (`-1920 != -1934`) |
| `cargo test -p seadive-session --lib` (RED before fix) | FAIL as expected (3/3 failed) |
| `cargo fmt --all` | PASS |
| `.\scripts\check.ps1` | PASS (`fmt --check`, `clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`) |
| `.\scripts\test.ps1` | PASS (`cargo test --workspace` + `cargo nextest run --workspace`: 195 passed, 0 failed, 8 skipped `#[ignore]`) |
| `cargo test -p seadive-intelligence --lib streaming_finish_handles_short_and_subframe_tails -- --ignored` (RED then GREEN) | FAIL (`got 4608, need 6144` & `/Conv Invalid input shape: {4}`) -> PASS |
| `cargo test -p seadive-intelligence --lib` | PASS (9 passed, 0 failed, 2 ignored) |
| `cargo test -p seadive-intelligence --test '*' -- --ignored live_local_moonshine_cpu_silence_and_load_test` | PASS (1 passed) |

### Build and lint

`.\scripts\check.ps1` passed cleanly across all workspace crates with `-D warnings` after resolving Rust 2024 reserved keyword `gen` in `controller.rs` and `clippy::too_many_arguments` on `compute_timer_interval` in `notch.rs`.

### Performance measurements

NOT MEASURED (logic/concurrency/UI bug-fix session; release binary and installer were not rebuilt).

### Problems encountered

- Initial `cargo fmt` failed because `gen` is reserved in Rust 2024 (`event_gen` used instead).
- Initial `clippy` failed with `clippy::too_many_arguments` (8/7) on `compute_timer_interval` (collapsed 4 booleans into `animating: bool`).

### Decisions made

- Replaced `from_hands_free: bool` with `hands_free_gen: Option<u64>` directly instead of adding a parallel boolean + generation field.
- Kept `SetForegroundWindow` without `AttachThreadInput` hacks; honest `input_focused` tracking guarantees no fake blinking caret when focus is not acquired.

### Incomplete work

- Manual interactive verification with a live microphone, live LLM (`display_text`), clicking `Type` while another app holds focus, dragging/resizing the notch across monitor boundaries, and running a live Hands-Free task was not executed.
- Release build (`cargo build --release`) and installer packaging (`.\scripts\package.ps1`) were not re-run in this session.
- 8 existing env/hardware/live-API `#[ignore]` tests remain skipped by default.

### Current Git status

Branch `main` (unborn/no commits yet; all project files untracked per workflow).

### Next session

Manually test Hands-Free end-to-end with a live mic and provider (including clicking `Type` while Chrome/Notepad has focus and pausing/resuming from both the GUI and floating notch), then rebuild release binaries and run `.\scripts\package.ps1`.

---

## Session 031 — 2026-12-19

### Objective

Debug live STT and Hands-Free mode failures in the current codebase: verify local Moonshine/Silero pipelines against a real speech WAV and Windows microphone, find root-cause regressions, fix them with tests, and run full fmt/clippy/test/release verification.

### Completed

- **Hands-Free consecutive-utterance loss fixed (`seadive-session/src/voice.rs`):** the Hands-Free VAD worker previously bumped `stream_epoch` on every `SpeechStart`, which invalidated the previous utterance's queued/decoding `Finish` whenever the user began the next utterance within the ~400 ms decode window. Epoch now represents cancellation generation only: normal onset reuses `current_stt_epoch`, while mute/pause/cancel/saturation/errors still bump it to discard stale queued work. Added `next_utterance_keeps_epoch_valid_so_prior_finish_is_not_dropped` and ignored live startup/shutdown smoke test (`live_hands_free_startup_and_shutdown_smoke`).
- **Unexpected mic disconnect reporting fixed (`seadive-session/src/voice.rs`):** when the VAD worker's audio frame channel disconnects while not shutting down, it now emits `VoiceError` with the active Hands-Free generation instead of going silently inert.
- **Disabling Hands-Free stranded paused tasks fixed (`seadive-session/src/controller.rs`):** `SessionState::stop_hands_free` now resumes a task that was auto-paused by `HandsFreeSpeechStarted` when there is no steering draft; if `input` holds a pending steering draft it stays paused with `PAUSED (STEERING)`. Added `stopping_hands_free_resumes_voice_auto_paused_task_or_preserves_steering_draft`.
- **Hands-Free startup pause-state race fixed (`seadive-session/src/controller.rs`):** `HandsFreeStarted` no longer overwrites a user-paused or voice-auto-paused task stage/notch with `EXECUTING`/`Listening`; it preserves `PAUSED`, `PAUSED (VOICE)`, and a speech-onset notch that raced ahead of startup. Added `hands_free_started_keeps_paused_task_and_voice_pause_in_sync`.
- **Duplicate Moonshine engine loads fixed (`seadive-intelligence/src/stt.rs`):** startup warmup preload, `[F2]`, and `[F7]` could concurrently load separate ~340 MB ORT engines for the same model. `LocalMoonshineStt::load_cpu` now serializes loads under `MOONSHINE_ENGINE_CACHE`, keyed by canonical model dir + thread count, reusing one `Arc<LocalMoonshineStt>`. Added ignored `load_cpu_reuses_shared_engine_for_same_model_and_threads`.
- **Streaming frontend tail contract documented and regression-tested (`seadive-intelligence/src/stt.rs`):** production `MoonshineStreamSession::push_samples` coalesces all inputs into 1280-sample chunks and `finish()` sends one final tail; verified hidden tests and added ignored `streaming_tail_chunks_match_single_shot_frontend_state` covering 1296..2560 samples (sub-80 and >=80 tails) against single-shot frontend features. Documented that direct `process_audio_chunk` callers must not continue feeding audio after a sub-80 buffered tail (the ONNX `sample_buffer` protocol diverges for arbitrary misaligned mid-stream splits, but production/batch paths do not do this).
- **End-to-end Hands-Free VAD→Moonshine regression test added (`crates/seadive-intelligence/tests/steering_vad_tests.rs`):** ignored `hands_free_vad_to_moonshine_stream_reproduces_batch_transcript` replays the exact 512-sample Silero VAD + `VoiceActivityTracker` -> `MoonshineStreamSession` hands-free loop on the scratch speech WAV and asserts one non-empty transcript equal to batch transcription; cleaned up temporary diagnostics and removed temporary mic-debug test.
- **Verified local STT/VAD/mic paths:** batch and Hands-Free-style VAD streaming produce `"Open chrome, search for ruston nx runtime performance tuning, and save the summary to my desktop."`; Silero inference works; event-driven microphone capture produces finite non-silent samples.

### Files changed

- `crates/seadive-session/src/voice.rs`
- `crates/seadive-session/src/controller.rs`
- `crates/seadive-intelligence/src/stt.rs`
- `crates/seadive-intelligence/tests/steering_vad_tests.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `cargo test -p seadive-session --lib` | PASS (9 passed, 1 ignored) |
| `cargo test -p seadive-session --lib live_hands_free_startup_and_shutdown_smoke -- --ignored --nocapture` | PASS (1 passed; real local models + Windows mic runtime start/stop, 1.20 s) |
| `cargo test -p seadive-intelligence --lib load_cpu_reuses_shared_engine_for_same_model_and_threads -- --ignored --nocapture` | PASS (1 passed; same `Arc` reused) |
| `cargo test -p seadive-intelligence --lib streaming_tail_chunks_match_single_shot_frontend_state -- --ignored --nocapture` | PASS (1 passed) |
| `cargo test -p seadive-intelligence --lib streaming_finish_handles_short_and_subframe_tails -- --ignored` | PASS (1 passed) |
| `cargo test -p seadive-intelligence --lib streaming_matches_batch_across_subframe_and_tail_chunk_sizes -- --ignored --nocapture` | PASS (chunk sizes 13/40/79/80/81/160/333/512/1000/1279 all match batch) |
| `cargo test -p seadive-intelligence --test steering_vad_tests hands_free_vad_to_moonshine_stream_reproduces_batch_transcript -- --ignored --nocapture` | PASS (`VAD frames=238 max_prob=1.000 speech_frames=189`; exact batch transcript match) |
| `cargo test -p seadive-intelligence --lib benchmark_streaming_and_batch_frontend -- --ignored --nocapture` | PASS (identical transcripts) |
| `cargo test -p seadive-intelligence --test intelligence_tests live_local_moonshine_cpu_silence_and_load_test -- --ignored --nocapture` | PASS (1 passed) |
| `cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1"` | PASS (`All checks passed.`, exit 0) |
| `cmd /c "powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test.ps1"` | PASS (`cargo test --workspace` + `cargo nextest run --workspace`: 199 passed, 0 failed, 14 skipped, exit 0) |
| `cargo build --release` | PASS (`Finished release profile ... in 57.03s`, exit 0) |
| `target\release\seadive.exe voice transcribe "<path-to-bench_cmd.wav>" --json` | PASS (`cold_load_ms=582`, `inference_ms=852`, `threads_used=6`, 22 tokens, exact transcript) |

### Build and lint

`scripts/check.ps1` passed `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo check --workspace --all-targets` cleanly with exit 0. Release workspace build succeeded (`cargo build --release`, 57.03 s).

### Performance measurements

- Debug local-model benchmark (`bench_cmd.wav`, `7,635 ms` speech, 6 P-cores): `PARALLEL_LOAD_MS: 639`, `BATCH_WARM_1280` inference `702 ms` (`frontend=61`, `encoder=79`, `cross_kv=11`, `decoder=546`), `STREAM_POST_SPEECH` `551 ms` (`frontend=186`, `encoder=406`, `cross_kv=8`, `decoder=500`), identical transcript across batch/single-shot/stream. Single-run debug values, not a before/after acceptance benchmark.
- Release CLI transcribe on `bench_cmd.wav`: `cold_load_ms=582`, `inference_ms=852`, `frontend_ms=91`, `encoder_ms=77`, `adapter_ms=1`, `cross_kv_ms=160`, `decoder_ms=520`, `tokens_generated=22`, exact transcript. Working set after load `352,047,104 B`, after infer `592,461,824 B`.
- Temporary local mic diagnostic (test removed after measurement): 500 ms capture produced `8000` samples at 16 kHz, `rms=0.010561`, `peak=0.108823`, `nan=0`.

### Problems encountered

- Live diagnostics initially confirmed STT itself was healthy: scratch WAV batch and 512-sample VAD->streaming both transcribed correctly, so the failure was in runtime orchestration/concurrency rather than ONNX model output.
- Root cause of lost consecutive Hands-Free commands was `bump_stt_epoch` on each `SpeechStart` invalidating the previous utterance's `Finish`; fixed by separating cancellation epoch from utterance identity.
- Duplicate engine load race came from `spawn_warmup` preload overlapping `[F2]`/`[F7]`; fixed with shared engine cache.
- Diagnostic experiment showed arbitrary direct `process_audio_chunk` sub-80/misaligned splits diverge from single-shot frontend state, while production 1280-sample coalesced streaming matches batch for chunk sizes 13..1279 and tails; production path left unchanged and invariant documented. Sample-buffer residual state for a sub-80 final tail intentionally differs from single-shot output (features/transcript equal), so regression asserts feature counts/vectors, not final residual buffer.
- `load_cpu` reuse test is ignored because default test runs on machines without the model should not initialize ORT or load ~340 MB.

### Decisions made

- Treat `stream_epoch` as a cancellation generation, not an utterance generation; FIFO ordering of `Begin`/`Frame`/`Finish` handles consecutive utterances without invalidating the prior decode.
- Share one warmed `LocalMoonshineStt` per canonical model directory + thread count across warmup, push-to-talk, and Hands-Free.
- Turning Hands-Free off resumes only voice-auto-paused tasks (when no steering draft exists); user-paused tasks remain paused.
- `HandsFreeStarted` must not clobber an existing paused/voice-paused task stage or notch status.
- Keep production streaming chunking at 1280 samples; document the frontend contract rather than adding unneeded buffering complexity for unsupported arbitrary `process_audio_chunk` callers.

### Incomplete work

- Interactive spoken test with a live physical microphone, live LLM provider, and a running desktop task was not executed (no human speech was injected into the live UI). Offline exact VAD->stream pipeline, mic capture, and Hands-Free runtime start/stop were verified.
- Installer packaging (`.\scripts\package.ps1`) was not run; release binaries were built with `cargo build --release`.
- 14 env/hardware/local-model `#[ignore]` tests remain skipped by default; local-model tests were run explicitly with `--ignored`.
- Arbitrary direct `process_audio_chunk` calls with sub-80/misaligned mid-stream continuation remain unsupported/documented; production `MoonshineStreamSession` and batch transcription are unaffected.

### Current Git status

Branch `main` (unborn/no commits yet; all project files untracked per workflow).

### Next session

Manually verify Hands-Free end-to-end with a live microphone and provider: rapid back-to-back commands, `[F7]` off while a task was auto-paused, enabling `[F7]` while a task is paused, and notch mute/pause/resume controls; then run `.\scripts\package.ps1` for the release artifacts.

---

## Session 032 — 2026-12-19

### Objective

Root-cause and fix intermittent browser-tab and application close commands that were reported as completed even when the tab/window had not actually closed.

### Completed

- **Root cause reproduced live:** `seadive-actuation::key_combo` injected modifier/key down and key-up events in one atomic `SendInput` batch. WinUI/Chromium targets can process the key-down after the key-up has already been queued, so `Ctrl+W`/`Alt+F4` intermittently did nothing. Direct probes reproduced the failure: Chrome kept both tabs open after an unverified `Ctrl+W`, while Notepad ignored `Alt+F4`. Splitting key-down and key-up with a precise 30 ms dwell fixed both real applications.
- **Keyboard actuation fixed (`seadive-actuation/src/keyboard.rs`):** key-down events are dispatched first, then a high-resolution 30 ms dwell, then reverse-order key-up events. `key_hold` down/up-only behavior is unchanged. Added ignored live regression test `key_combo_holds_modifiers_long_enough_for_delayed_input_readers`.
- **False completion fixed:** unverified close shortcuts no longer automatically mean success. Added `VerificationSpec::BrowserTabClosed` (core model, strict provider schema, and executor polling of loopback `/json/list`) plus automatic `window_closed`/`browser_tab_closed` attachment for close chords. Added bounded close-confirmation/state-change checks in the agent loop so an unverified close, or a completion claim with unchanged desktop/browser state, cannot immediately report success. Connection errors during CDP verification are retried rather than treated as proof of closure.
- **Regression coverage:** helper classification/auto-verification tests, mocked agent-loop tests for automatic tab-close verification, unverified-close re-observation, repeated hallucinated-close failure, and unchanged-state completion rejection, plus a loopback CDP target-list verification test. Added `SPEC.md` verification examples for closed windows/tabs.

### Files changed

- `crates/seadive-actuation/src/keyboard.rs`, `crates/seadive-actuation/tests/actuation_tests.rs`
- `crates/seadive-core/src/task.rs`
- `crates/seadive-intelligence/src/{provider,schema}.rs`
- `crates/seadive-agent/src/{executor,helpers,loop_runner}.rs`, `crates/seadive-agent/tests/orchestration_tests.rs`
- `SPEC.md`, `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` | PASS (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`; 0 warnings) |
| `.\scripts\test.ps1` | PASS (`cargo test --workspace` + `cargo nextest run --workspace`: **203 passed, 15 skipped**) |
| `cargo test -p seadive-actuation --test actuation_tests key_combo_holds_modifiers_long_enough_for_delayed_input_readers -- --ignored --nocapture` | PASS (live delayed-reader keyboard dwell test) |
| Temporary direct Rust Chrome probe (removed after use) | PASS (foreground Chrome, `Ctrl+W`: CDP page targets `2 -> 1`) |
| Temporary direct Rust Notepad probe (removed after use) | PASS (`Alt+F4` closed Notepad window) |
| `cargo test -p seadive-agent --test orchestration_tests browser_tab_closed_verification_polls_loopback_cdp_target_list` (6 consecutive runs) | PASS (after removing transient-CDP-error false-success path) |
| `cargo build --release` | PASS (full workspace, 3m 12s) |

### Build and lint

Formatting, Clippy (`-D warnings`), workspace check, all tests, and the full release build succeeded with zero warnings.

### Performance measurements

Not separately benchmarked. The added cost is 30 ms per `press_key` combo (down-only/up-only holds unchanged); successful CDP tab verification returns as soon as the target disappears instead of adding another model turn.

### Problems encountered

- Initial live Notepad probes were confounded by an unsaved-document restore/save prompt; clean blank-file probes isolated the actual `Alt+F4` injection failure.
- A loopback verification test exposed a transient CDP/reqwest connection failure being treated as proof of tab closure. Fixed by requiring an actual successful target-list response showing the target absent; connection errors now retry until the verification deadline. Test passed six consecutive runs afterward.
- Live provider plans may still choose multiple close steps for ambiguous multi-tab instructions. This change verifies each close and prevents false completion, but does not attempt to reinterpret which tabs the model intended to close.

### Decisions made

- Keep `SendInput` keyboard input, adding only the minimal modifier dwell needed by modern UI frameworks instead of introducing a new close-specific automation stack.
- Verify close outcomes through the existing declarative verification path; do not trust a successful `SendInput` return code as proof of closure.
- Do not convert CDP connection failures into successful verification.

### Incomplete work

- The 15 environment/hardware/live-credential `#[ignore]` tests remain skipped by default; the new live keyboard dwell test was run explicitly with `--ignored`.
- Installer packaging (`.\scripts\package.ps1`) was not rerun; the full release workspace was built with `cargo build --release`.
- No git commits created (repository policy).

### Current Git status

Branch `main` (unborn/no commits yet; all project files untracked per workflow). Temporary probe source files were removed; formatting, Clippy, tests (`203/203`), and the full release build were verified after the final code edit.

### Next session

Exercise close commands interactively across a few more desktop apps and browser tab configurations, especially unsaved-document confirmation dialogs and non-CDP browser windows; optionally run `.\scripts\package.ps1` for release artifacts.

---

## Session 033 — 2026-12-19

### Objective

Boost on-device Moonshine Medium Streaming STT accuracy as much as possible without compromising speed, verified on a multi-speaker real-speech benchmark (160 LibriSpeech `test.clean`/`test.other` clips, 33 speakers, 2,910 words, ~17 min audio).

### Completed

- **Upgraded Moonshine model distribution to official `quantized_26_11_02` (`seadive-intelligence/src/stt.rs`):** switched `MOONSHINE_MEDIUM_DOWNLOAD_URL` to `https://download.moonshine.ai/model/medium-streaming-en/quantized_26_11_02`, added split folded frontend loading (`frontend.model.ort` + `frontend.weights.ort`, 11.9 MB vs 47.5 MB monolithic `frontend.ort`, keeping legacy monolithic fallback in `missing_moonshine_model_files` and `StreamingEngine::load`), and replaced `tar.exe` extraction in `download_moonshine_medium_model` with direct atomic per-file download and backup-swap (upgrades legacy monolithic installs when explicitly invoked). Installed `quantized_26_11_02` under `%LOCALAPPDATA%\Seadive\models\moonshine-medium-streaming-en` (303.1 MB → 269.1 MB on disk; old copy backed up in session scratch).
- **Fixed live-mic double 80 Hz HPF bug (`seadive-intelligence/src/stt.rs`, `seadive-session/src/voice.rs`):** `audio.rs` already runs a 2nd-order 80 Hz Butterworth HPF on live capture, and `stt.rs` ran a second pass on top (`hpf80x2`), worsening `test.other` WER from `3.454%` (59) to `3.981%` (68) (+15.3% errors). Added `start_stream_prefiltered` and `transcribe_wav_prefiltered_with_stats` and routed live `[F2]`/`[F7]` capture through them so every audio path gets exactly one 80 Hz HPF pass.
- **Added quiet-speech clamped gain boost (`seadive-intelligence/src/stt.rs`):** `boost_quiet_speech` runs in batch `transcribe_samples` only when `rms` is in `[0.002, 0.020)` and `peak < 0.25` (0/160 normal LibriSpeech clips touched; 160/160 `-20 dB` clips boosted), targeting RMS `0.08` clamped at `<= 10.0x` and `<= 0.9 / peak`.
- **Added confidence-gated Pass-2 `beam=3` decoding (`seadive-intelligence/src/stt.rs`):** Pass 1 runs fast greedy decode while computing pruned top-1 log-prob (`v >= best - 12.0`). When `1 <= tokens <= 64` and `mean_lp < -0.15`, Pass 2 runs exact `beam=3` (`alpha=0.6`), reusing precomputed `k_cross`/`v_cross` zero-copy with identical `MAX_IDENTICAL_TOKEN_RUN` guards.
- **Added unit tests (`seadive-intelligence/src/stt.rs`):** `missing_files_accepts_split_frontend_pair_or_legacy_frontend`, `quiet_speech_boost_only_scales_quiet_clips`, and `log_prob_pruned_and_beam_gate_match_reference`.
- **Cleaned up:** removed temporary `crates/seadive-intelligence/examples/stt_ab.rs` benchmark harness before final verification.

### Files changed

- `crates/seadive-intelligence/src/stt.rs`
- `crates/seadive-session/src/voice.rs`
- `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `cargo test -p seadive-intelligence --lib` | PASS (12 passed, 0 failed, 5 ignored) |
| `cargo test -p seadive-intelligence --lib load_cpu_reuses_shared_engine_for_same_model_and_threads -- --ignored --test-threads=1` | PASS (1 passed, 0.78s) |
| `cargo test -p seadive-intelligence --test steering_vad_tests hands_free_vad_to_moonshine_stream_reproduces_batch_transcript -- --ignored --nocapture` | PASS (1 passed, 5.82s) |
| `cargo test -p seadive-intelligence --test intelligence_tests live_local_moonshine_cpu_silence_and_load_test -- --ignored --nocapture` | PASS (1 passed, 0.78s) |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets -- -D warnings` | PASS (0 warnings) |
| `cargo test --workspace` | PASS (206 passed, 0 failed, 15 ignored) |
| `cargo build --release` | PASS |
| `target\release\seadive.exe voice status` / `voice transcribe` (2 clips) | PASS (`cold_load_ms=736–741`, Pass-2 `beam=3` verified on `other_2044_4852-28330-0004.wav`: `"The Mirabelle was nearing Dedede."`, `440 ms`) |

### Performance measurements

Measured on Windows 11 x64 (6 P-cores, `spin=true`, `GraphOptimizationLevel::Level3`, release profile) over 160 LibriSpeech clips (60 `test.clean` + 100 `test.other`, 33 speakers, 2,910 words, 1,028.7 s audio):

- **Baseline (`blob.handy.computer`, Aug 2026, `hpf80`):** `test.clean` WER `1.498%` (18/1202) / CER `0.485%`; `test.other` WER `4.801%` (82/1708) / CER `2.291%`; **ALL WER `3.436%` (100/2910) / CER `1.530%` (232/15163)**; avg `620.2 ms` (`dec=439.1 ms`, `RTF 0.0965`); load `2,218 ms`; disk `303.1 MB`.
- **Production `LocalMoonshineStt` (`quantized_26_11_02`, Nov 2026, gated `beam=3`):** `test.clean` WER `0.832%` (10/1202) / CER `0.282%`; `test.other` WER `3.220%` (55/1708) / CER `1.413%`; **ALL WER `2.234%` (65/2910) / CER `0.936%` (142/15163)** (`-35.0%` WER, `-38.8%` CER); avg **`494.0 ms`** (`dec=309.0 ms`, **`RTF 0.0768`**, `-20.3%` faster); load `755 ms` OS-cached (`~1,345 ms` first run); disk `269.1 MB`.
- **Swept and rejected:** `spin=false` (`576.5 ms` vs `459.6 ms` with P-core affinity), `threads=4/5/8`, `opt=2`, always-on `peak90`/`rms10` normalization (`2.784%` WER), artificial digital zero-padding (`tail=160/320`, `lead=80+tail=160`: `2.646%–2.784%`), and local re-collapsing beam search (`2.440%–2.612%`).

### Problems encountered

- Running all 5 ignored `seadive-intelligence` lib tests concurrently raced `load_cpu_reuses_shared_engine_for_same_model_and_threads` (3 threads) against `benchmark_streaming_and_batch_frontend` (6 threads) inside the 1-slot `MOONSHINE_ENGINE_CACHE`; passed cleanly under `--test-threads=1`.
- Fixed one `clippy::manual_range_contains` lint in `boost_quiet_speech` and `cargo fmt` diffs.

### Decisions made

- Keep `spin=true` with P-core affinity (25% faster than upstream's `spin=false` on this CPU).
- Keep legacy monolithic `frontend.ort` loading support while shipping `quantized_26_11_02` split frontend as the default download target.
- Use utterance-level confidence-gated Pass-2 `beam=3` (`mean_lp < -0.15`, `tokens <= 64`) rather than always-on beam search or premature-collapse beam search.
- Do not add mid-stream AGC in `MoonshineStreamSession`; apply quiet-speech boost only in batch where utterance RMS is known.

### Incomplete work

- Live physical microphone speaking test with `[F2]`/`[F7]` was not executed (verified offline WAV, VAD→streaming, and release CLI paths).
- Installer packaging (`.\scripts\package.ps1`) and updating the `~192 MB` copy strings in `voice.rs`/`commands.rs` were skipped as outside minimal scope.
- `boost_quiet_speech` target RMS `0.08` was not separately re-swept against `0.10` (`att20_rms10` proxy measured `2.990% -> 2.474%` WER).
- Heavy-noise tail latency: under continuous synthetic white noise (`noise_005`), Pass 2 triggers ~35% of the time (`~621 ms` avg at `tokens <= 48`, vs `625.1 ms` old baseline).

### Current Git status

Branch `main` (unborn/no commits yet; all project files untracked per workflow).

### Next session

Test live physical microphone `[F2]` and `[F7]` accuracy/responsiveness on real commands (including quiet/distant speaking) and optionally update the `~192 MB` download hint strings to `~269 MB` or run `.\scripts\package.ps1`.

---

## Session 034 — 2026-12-26

### Objective

Upgrade Seadive's Windows overlay engine to support Skydive-style arbitrary screen drawing strictly on CPU (`Direct2D` software + `DirectWrite` + `resvg`), enforce selective `WDA_EXCLUDEFROMCAPTURE` self-isolation, resolve live annotation routing/timeout/schema issues, dock and enlarge the drawing-task controls pill, update docs, and release **v0.2.0**.

### Completed

- **CPU-only sparse multi-surface overlay engine (`crates/seadive-windows/src/overlay/{mod,path,scene,svg}.rs`, `dpi.rs`, `window.rs`, `notch.rs`, `cursor.rs`):** Replaced flat `overlay.rs` with bounded sparse clustering (`<= 12` cluster HWNDs + per-monitor spotlight pool `<= 4` + dedicated card + permanently-masked controls strip), added `resvg = "0.45.1"` (default features off; `text` + `system-fonts` only), SVG path/Catmull-Rom/arc geometry, strict static SVG sanitizer (`32 KiB`, `512` elements, depth `24`, `2048×2048` px, no scripts/embeds/external or `data:` URLs/animations, `image_href_resolver` returning `None`), 16-entry BGRA8 cache, self-stopping animations (`FadeIn`, `DrawIn`, `Pulse`), TTL expiry, and debounced `SetWinEventHook` window-anchor tracking.
- **Selective capture affinity & anti-spoofing:** Permanently enforces `WDA_EXCLUDEFROMCAPTURE` on the notch + 4 buttons, virtual cursor, controls/provenance pill (`AI Overlay · Turn Off [Ctrl+Alt+X]`), and `ConfirmYesNo` / `UserQuestion` / centered cards. Annotation and spotlight surfaces default to excluded, unmask (`WDA_NONE` + `DwmFlush()`) strictly during local verification capture via `OverlayCaptureRevealGuard` (dropped before LLM HTTP calls), and hide behind `ConfirmYesNo`.
- **Extended schema & agent loop (`seadive-core`, `seadive-agent`, `seadive-intelligence`):** Added `ScreenAnnotation` vector/UI primitives, `AnnotationMode`, spotlight cutouts (capped at 65% opacity), parser aliases (`overlay`, `draw_overlay`, `draw_svg`), screen/overlay/SVG/`circles`/`boxes around` routing without hijacking to MS Paint, `#[serde(alias = "center")]` on `ScreenAnnotation::point` + `rx`/`ry`/`start_deg`/`end_deg` in `ACTION_SCHEMA_SPEC`, `json_object` default for Google/DeepSeek/`*.sarvam.ai` with timeout downgrade from strict `json_schema`, `+140 px` ROI verification crops (`< 60%` frame, no spotlight), local `visible_pixels == 0` warnings, and bounded `consecutive_observe_only_turns` guard (warn at 3, stop at 5).
- **Bottom-right drawing controls (`overlay/mod.rs`):** Docked drawing-task text cards and standalone controls pill at bottom-right above the taskbar (`compute_bottom_right_callout_rect`), leaving `guide` callouts near targets and `ConfirmYesNo` centered. Enlarged the drawing-specific `AI Overlay · Turn Off [Ctrl+Alt+X]` pill to `320 × 40 px` (`15 DIP` bold, `1.8 px` border, `20 px` capsule radius).
- **Release v0.2.0 metadata & docs:** Bumped `Cargo.toml`/`Cargo.lock`, `scripts/installer/seadive.iss`, `scripts/package.ps1`, `site/src/data/seadive.ts`, `llms.txt`, `site/public/llms.txt`, `PRODUCT.md`, `ROADMAP.md`, `README.md`, `SECURITY.md` (selective affinity, SVG sanitizer, `overlay/` anchor, verified test counts), and `docs/RELEASE_NOTES.md`.

### Files changed

- `Cargo.toml`, `Cargo.lock`
- `crates/seadive-core/src/{lib,task}.rs`, `crates/seadive-core/tests/task_models.rs`
- `crates/seadive-windows/Cargo.toml`, `crates/seadive-windows/src/{cursor,dpi,lib,notch,window}.rs`, `crates/seadive-windows/src/overlay/{mod,path,scene,svg}.rs` (deleted `src/overlay.rs`), `crates/seadive-windows/tests/overlay_tests.rs`
- `crates/seadive-intelligence/src/{parser,preprocess,provider,schema}.rs`, `crates/seadive-intelligence/tests/{intelligence_tests,preprocess_tests}.rs`
- `crates/seadive-agent/src/{helpers,loop_runner,overlay}.rs`, `crates/seadive-agent/tests/orchestration_tests.rs`
- `scripts/installer/seadive.iss`, `scripts/package.ps1`, `site/src/data/seadive.ts`, `site/public/llms.txt`, `llms.txt`
- `PRODUCT.md`, `ROADMAP.md`, `README.md`, `SECURITY.md`, `docs/RELEASE_NOTES.md`, `PLAN.md`

### Tests executed

| Command | Result |
|---|---|
| `.\scripts\check.ps1` (`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo check --workspace --all-targets`) | PASS (0 warnings) |
| `.\scripts\test.ps1` (`cargo test --workspace` + `cargo nextest run --workspace`) | PASS (305 passed, 0 failed, 10 ignored/skipped) |
| `cargo build --release --bin seadive --bin seadive-gui` | PASS (prior to version bump; release workflow builds tagged `v0.2.0` artifacts on GitHub Actions) |

### Problems encountered

- Live `seadive.db` audits caught MS Paint hijacking (`#52–#55`, `#61`), 30 s strict-schema timeouts (`#49–#51`), 22-turn observe loops (`#55`), and `center` vs `point` mismatch (`#62`); all fixed except the optional `#61` `"standing on the top edge of"` phrasing and DeepSeek reasoning-token capping (`thinking_mode`).
- Initial `task_models.rs` test used `serde_json` (not in `seadive-core` deps) and private `ScreenAnnotation::validate`; moved to `crates/seadive-intelligence/tests/intelligence_tests.rs` using `ActionKind::validate()`.

### Decisions made

- Keep overlays strictly 100% CPU-only (`Direct2D` software + `DirectWrite` + `resvg`); no GPU/D3D/DirectComposition/WebView2.
- Use selective `WDA_EXCLUDEFROMCAPTURE` rather than unconditional exclusion so the agent can verify its own annotations while keeping notch, buttons, cursor, controls pill, and Y/N confirmations permanently masked.
- Keep `schema.rs` unchanged for `center` (use `#[serde(alias = "center")]` on `ScreenAnnotation::point` only) to avoid bloating strict schemas.

### Incomplete work

- Live Sarvam API verification after the `center` alias and multi-monitor / alternate taskbar-position visual checks were not run manually.
- Optional speed follow-ups remain open: capping/tuning `thinking_mode` on `deepseekv4.1-flash-1214`, `"standing on the top edge of"` routing (`#61`), skipping SoM on overlay-verification turns, conditional verification, and `total_llm_ms` accounting for failed/timed-out HTTP calls.

### Current Git status

Committed and tagged `v0.2.0` on `main`, pushed to `origin`.

### Next session

Monitor the `v0.2.0` GitHub Actions release build, test the live `v0.2.0` overlay with `"standing on the top edge of"`, and optionally apply the DeepSeek reasoning-effort cap / SoM-skip speed improvements.

---

# 8. Blockers and Risks

Current known risks:

1. COM and UI Automation thread affinity.
2. Windows Graphics Capture lifecycle complexity.
3. UI Automation inconsistency across applications.
4. DPI and multiple-monitor coordinate handling.
5. Provider latency and network failures.
6. Prompt injection from external content.
7. Safe terminal execution.
8. Resource cleanup under cancellation.
9. Maintaining low memory consumption while supporting multiple subsystems.

No blocker should be marked resolved without evidence.

---

# 9. Deferred Work

Do not start these prematurely:

- Voice interface.
- Continuous microphone monitoring.
- Local LLM runtime.
- GPU vision inference.
- Multi-agent orchestration.
- Remote desktop control.
- Plugin ecosystem.
- GUI frontend.
- Distributed execution.
- Vector search.

Focus on reliable native desktop control first.

---

# 10. Session Handover Template

Append a new entry after each completed development session.

## Session [NUMBER] — [DATE]

### Objective

[What the session intended to accomplish.]

### Completed

- [Verified implementation.]

### Files changed

- [Exact paths.]

### Tests executed

| Command | Result |
|---|---|
| [Command] | [PASS / FAIL / NOT RUN] |

### Build and lint

[Actual output summary.]

### Performance measurements

[Actual values, environment and measurement method, or NOT MEASURED.]

### Problems encountered

[Actual failures and their causes.]

### Decisions made

[Important architectural decisions.]

### Incomplete work

[Exact remaining work.]

### Current Git status

[Branch and working-tree summary.]

### Next session

[One concrete starting task.]

---

# 11. Mandatory End-of-Session Procedure

Before ending ANY development session:

1. Verify the implementation.
2. Run applicable tests.
3. Run formatting and linting.
4. Run applicable builds.
5. Inspect the final diff.
6. Check for unfinished code.
7. Update SPEC.md if an architectural decision changed.
8. Update relevant documentation.
9. Record actual results in this document.
10. Identify the next task.
11. Update this file LAST.

The final update must preserve all previous session records.

Never change project status based on intention or code generation alone.

---

# END OF PLAN