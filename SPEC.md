# SEADIVE — Technical Specification

**Document:** SPEC.md  
**Project:** Seadive  
**Version:** 0.1.0  
**Status:** Initial architecture baseline  
**Platform:** Windows 11 x64  
**Primary Language:** Rust  
**Interface:** Terminal-first  
**Intelligence:** Hybrid  
**Execution Model:** Local-first, event-driven, asynchronous

---

# 1. Product Overview

Seadive is a native Windows computer-use agent capable of understanding and operating a user's desktop through natural-language instructions.

It combines:

- Native Windows desktop integration.
- Structured UI Automation.
- Screen capture and visual perception.
- Mouse and keyboard control.
- Browser automation.
- Filesystem operations.
- Terminal and process interaction.
- Cloud-based AI reasoning.
- Optional local AI inference.
- Task memory and reusable workflows.

Seadive should behave as an intelligent computer operator rather than a conventional chatbot.

The user should be able to express an objective in natural language, allow Seadive to construct a plan, inspect the relevant environment, execute authorized actions, verify outcomes and recover from failures.

## 1.1 Product principles

1. Local-first execution.
2. Cloud-assisted reasoning.
3. Deterministic-first interaction.
4. Agentic reasoning when required.
5. Event-driven perception.
6. Explicit action verification.
7. Minimal resource consumption.
8. Strong security boundaries.
9. Modular and replaceable subsystems.
10. No unnecessary infrastructure.

## 1.2 Primary use cases

- Open and operate desktop applications.
- Navigate websites.
- Search and manage files.
- Read and interact with documents.
- Execute development workflows.
- Operate terminals and development tools.
- Perform multi-application tasks.
- Interpret unfamiliar interfaces.
- Record and replay workflows.
- Recover from unexpected application states.

---

# 2. Target Environment

## 2.1 Development hardware

Primary development machine:

- HP OMEN laptop.
- Intel Core Ultra 7 255H.
- NVIDIA RTX 5050 Laptop GPU.
- 8 GB GDDR7 VRAM.
- 24 GB DDR5 RAM.
- 1 TB NVMe SSD.

## 2.2 Operating system

Initial target:

- Windows 11 x64.

Architecture should not unnecessarily depend on a specific laptop model or GPU.

GPU acceleration is optional.

Core desktop interaction must function without NVIDIA CUDA or a dedicated GPU.

## 2.3 Development environment

- Rust stable toolchain.
- Cargo workspace.
- MSVC toolchain.
- Windows SDK.
- VS Code.
- Git.

Preferred development location:

    D:\Projects\Seadive

Toolchain and build-cache locations should be configurable.

---

# 3. High-Level Architecture

Seadive is initially a single-process modular application.

No microservices, mandatory local HTTP servers, message brokers, container orchestration or separate database servers.

## 3.1 Architectural layers

### Layer A — Terminal Interface

Responsibilities:

- Natural-language input.
- Interactive command interface.
- Task progress.
- Streaming output.
- Approval prompts.
- Cancellation.
- Status monitoring.
- Diagnostic commands.

Technology:
- Rust.
- Ratatui.
- Crossterm.
- Clap.

### Layer B — Agent Runtime

Responsibilities:

- Task lifecycle.
- Intent processing.
- Planning.
- Action scheduling.
- Execution coordination.
- Cancellation.
- Recovery.
- Verification.

Technology:
- Rust.
- Tokio.
- Typed internal interfaces.

### Layer C — Perception

Responsibilities:

- Active-window identification.
- Window enumeration.
- UI Automation.
- Accessibility-tree inspection.
- Screen capture.
- OCR.
- Change detection.
- Observation construction.

Technology:
- Windows UI Automation.
- Windows Graphics Capture.
- Windows OCR where suitable.
- Optional image-processing libraries.

### Layer D — Actuation

Responsibilities:

- Mouse input.
- Keyboard input.
- Window activation.
- UI Automation control patterns.
- Application launching.
- Native Windows interaction.

Technology:
- Win32.
- Windows UI Automation.
- SendInput.
- Native process APIs.

### Layer E — Intelligence

Responsibilities:

- Natural-language interpretation.
- Planning.
- Ambiguity resolution.
- Tool selection.
- Visual reasoning.
- Recovery planning.

Technology:
- Provider-independent Rust interface.
- Cloud model API.
- Optional local model adapter.

### Layer F — Memory and Workflow

Responsibilities:

- Task history.
- Action history.
- Reusable workflows.
- Configuration.
- Execution metadata.
- Context retrieval.

Technology:
- SQLite.
- Serde.
- BLAKE3 where content fingerprints are useful.

### Layer G — Safety and Telemetry

Responsibilities:

- Action authorization.
- Permission policies.
- Sensitive-data handling.
- Audit history.
- Diagnostics.
- Performance monitoring.

Technology:
- Rust.
- Tracing.
- Windows Credential Manager.

---

# 4. Repository Architecture

Use a Cargo workspace.

    Seadive/
    ├── Cargo.toml
    ├── Cargo.lock
    ├── rust-toolchain.toml
    ├── .gitignore
    ├── README.md
    ├── AGENT.md
    ├── SPEC.md
    ├── PLAN.md
    │
    ├── crates/
    │   ├── seadive-cli/
    │   ├── seadive-core/
    │   ├── seadive-runtime/
    │   ├── seadive-agent/
    │   ├── seadive-intelligence/
    │   ├── seadive-perception/
    │   ├── seadive-windows/
    │   ├── seadive-capture/
    │   ├── seadive-actuation/
    │   ├── seadive-browser/
    │   ├── seadive-safety/
    │   ├── seadive-memory/
    │   └── seadive-telemetry/
    │
    ├── tests/
    │   ├── fixtures/
    │   ├── integration/
    │   ├── windows/
    │   ├── agent/
    │   └── security/
    │
    ├── benches/
    ├── examples/
    ├── docs/
    │   ├── ADR/
    │   ├── architecture/
    │   ├── development/
    │   └── benchmarks/
    │
    └── scripts/
        ├── check.ps1
        ├── test.ps1
        ├── benchmark.ps1
        └── package.ps1

Crates must be introduced incrementally. Do not create empty crates merely to make the directory structure look complete.

## 4.1 Crate responsibilities

### seadive-core

Shared types, traits, configuration-independent domain models and error types.

Must not contain:
- Windows-specific calls.
- Network clients.
- Database access.
- Terminal UI.

### seadive-runtime

Async runtime integration, scheduling, task supervision, shutdown and cancellation.

### seadive-agent

Task planning, lifecycle management, execution coordination and recovery.

### seadive-intelligence

Provider abstraction, model adapters, request construction, structured response parsing and provider-specific error handling.

### seadive-perception

Observation models, UI-tree processing, OCR coordination, screen-change detection and state comparison.

### seadive-windows

Windows-specific APIs, UI Automation, process information, window enumeration and COM integration.

### seadive-capture

Windows Graphics Capture integration and capture resource lifecycle.

### seadive-actuation

Validated desktop actions, native mouse and keyboard input, UI Automation control patterns and action verification.

### seadive-browser

Browser-specific automation through supported browser protocols.

Prefer Chrome DevTools Protocol for an initial lightweight adapter. Do not make Node.js or Playwright a mandatory runtime dependency.

### seadive-safety

Authorization, permissions, input validation, approval workflows and policy enforcement.

### seadive-memory

SQLite persistence, sessions, tasks, action records and workflow history.

### seadive-telemetry

Structured logging, diagnostic events, performance metrics and tracing.

### seadive-cli

CLI commands, interactive terminal interface and user-facing output.

---

# 5. Technology Stack

## 5.1 Language and runtime

Primary language: Rust stable.

Async runtime: Tokio.

Serialization:
- Serde.
- Serde JSON.

Error handling:
- Thiserror.
- Anyhow where contextual application errors are appropriate.

## 5.2 Terminal interface

- Ratatui.
- Crossterm.
- Clap.

The terminal must remain responsive during long-running operations.

Use a dedicated UI event loop and bounded channels for communication with the runtime.

## 5.3 Windows integration

- windows-rs.
- Win32 APIs.
- WinRT APIs.
- Microsoft UI Automation.
- Windows Graphics Capture.
- SendInput.
- Native process APIs.

Use feature-gated Windows APIs and minimize the enabled Windows crate features.

COM and UI Automation operations must respect apartment initialization and interface thread affinity.

## 5.4 Networking

- Reqwest for HTTP.
- Tokio Tungstenite when streaming WebSocket communication is required.
- Rustls-based TLS where supported and appropriate.

Use persistent connections when supported.

Implement request timeouts, bounded retries and explicit cancellation.

## 5.5 Persistence

SQLite for local task history and workflow storage.

The database must:
- Support schema migrations.
- Handle database locking.
- Use parameterized queries.
- Avoid storing secrets.
- Avoid storing screenshots by default.
- Recover cleanly from interrupted writes.

## 5.6 Configuration

Use layered configuration:

1. Built-in defaults.
2. User configuration file.
3. Environment variables where appropriate.
4. Explicit CLI overrides.

Suggested configuration location:

    %APPDATA%\Seadive\config.toml

Secrets must not be stored in this file.

Use Windows Credential Manager.

## 5.7 Dependency policy

Do not add all proposed dependencies immediately.

Evaluate each crate when its subsystem is implemented.

Avoid duplicate libraries that provide overlapping functionality.

---

# 6. Intelligence Architecture

## 6.1 Hybrid model

Seadive uses local deterministic execution and cloud-assisted reasoning.

The model must not directly control the operating system.

It can only request actions through a structured tool interface.

## 6.2 Provider abstraction

Define a provider-independent interface.

Conceptual contract:

    trait IntelligenceProvider {
        async fn plan(context) -> Result<AgentPlan>;
        async fn interpret(observation) -> Result<Interpretation>;
        async fn recover(failure) -> Result<RecoveryPlan>;
    }

The implementation may use an async trait crate or stable Rust language features supported by the chosen toolchain.

Provider adapters:

- OpenAIProvider.
- Optional additional cloud providers.
- LocalModelProvider, later.
- MockProvider for testing.

## 6.3 Reasoning strategy

Use a four-level intelligence hierarchy.

LEVEL 1 — Deterministic execution

Known operations, saved workflows, direct UI Automation and browser selectors.

No model call.

LEVEL 2 — Lightweight local perception

Accessibility metadata, OCR and screen-region analysis.

No cloud model unless necessary.

LEVEL 3 — Cloud reasoning

Natural-language planning, ambiguity resolution and recovery.

LEVEL 4 — Vision reasoning

On-demand visual interpretation for inaccessible or unfamiliar interfaces.

## 6.4 Context construction

Build compact task-specific contexts.

Include only:
- Relevant active window.
- Relevant process metadata.
- Relevant UI elements.
- Recent action results.
- Relevant state changes.
- User-authorized content needed for the task.

Do not transmit unrelated open-window content.

Sensitive information must be filtered before transmission.

## 6.5 Model output validation

All model responses are untrusted.

Validate:
- Schema.
- Action type.
- Argument types.
- String lengths.
- Numeric ranges.
- Target identity.
- URL policy.
- Filesystem scope.
- Permission requirements.
- Action count.
- Execution deadlines.

Malformed responses must never reach the actuation layer.

## 6.6 Provider failure behavior

Support:
- Timeouts.
- Rate limits.
- Network disconnection.
- Authentication failure.
- Malformed output.
- Provider errors.
- Cancellation.

A provider failure must not cause uncontrolled desktop actions.

---

# 7. Windows Perception Architecture

## 7.1 Primary observation: UI Automation

Use Microsoft's UI Automation interfaces.

Extract relevant information:
- Window identity.
- Process ID.
- Control type.
- Accessible name.
- Automation ID.
- Enabled state.
- Focus state.
- Bounding rectangle.
- Supported control patterns.

Prefer targeted subtree queries over repeatedly extracting the entire accessibility tree.

Handle stale elements by re-resolving targets.

## 7.2 Secondary observation: Graphics Capture

Use Windows Graphics Capture.

Required functionality:
- Capture an individual window.
- Capture the desktop when authorized.
- Handle window resizing.
- Handle window closure.
- Handle display changes.
- Release capture resources promptly.
- Support frame-difference detection.

Do not implement unconditional high-frequency screenshot polling.

## 7.3 OCR

Use Windows OCR initially.

OCR is a fallback for interfaces where accessibility metadata is missing or insufficient.

Keep OCR execution asynchronous and avoid processing unchanged regions.

## 7.4 Observation representation

Observation should be a compact, typed domain model.

Possible fields:

- Active window.
- Process identity.
- Window dimensions.
- Relevant UI elements.
- Focused element.
- Recent changes.
- Capture reference.
- Observation timestamp.

Avoid repeatedly serializing large UI trees.

---

# 8. Actuation Architecture

## 8.1 Action types

Initial action set:

- Click.
- Double click.
- Right click.
- Type text.
- Press key.
- Key combination.
- Scroll.
- Focus window.
- Invoke UI Automation control.
- Set accessible value.
- Select control item.
- Launch application.
- Open file or directory.
- Capture observation.
- Wait for a state condition.

## 8.2 Target types

Maintain separate target types:

- UI Automation element.
- Screen coordinate.
- Window-relative coordinate.
- Window handle.
- Browser DOM element.

Never silently convert one target type into another.

## 8.3 Action lifecycle

Every action must have:

1. Validated target.
2. Preconditions.
3. Authorization result.
4. Execution timeout.
5. Execution result.
6. Verification condition.
7. Recovery strategy where appropriate.

## 8.4 Coordinate handling

Account for:
- DPI scaling.
- Multiple monitors.
- Negative screen coordinates.
- Window movement.
- Display resolution changes.
- Window-relative positioning.

Coordinates must be revalidated before execution.

## 8.5 Action batching

Support small bounded action batches.

Do not blindly execute long model-generated sequences.

Revalidate important state transitions between actions.

---

# 9. Browser and Application Integration

## 9.1 Browser

Browser automation is a separate capability.

Use CDP where available and authorized.

Responsibilities:
- Discover browser targets.
- Inspect page state.
- Navigate.
- Locate DOM elements.
- Click and type.
- Extract relevant page content.
- Detect navigation completion.

Use native UI Automation or visual fallback when CDP is unavailable.

Never assume a browser debugging endpoint is trustworthy merely because it is local.

Do not expose debugging ports to the network.

## 9.2 Filesystem

Support:
- Directory enumeration.
- File search.
- File reading.
- File creation.
- File modification.
- File movement.
- File deletion.

Filesystem access must follow configured scope and authorization policy.

Validate canonical paths and handle symbolic links and reparse points appropriately.

## 9.3 Terminal

Support controlled process execution.

Requirements:
- Explicit executable selection.
- Argument-array invocation.
- Working-directory validation.
- Timeout.
- Cancellation.
- Output capture.
- Exit-code verification.
- Resource limits where practical.

Do not execute untrusted generated code in the main agent process.

## 9.4 Application launching

Use native process creation.

Avoid unnecessary shell intermediaries.

Track launched process identity and lifecycle.

---

# 10. Agent Orchestration

## 10.1 Task lifecycle

    IDLE
      |
      v
    UNDERSTANDING
      |
      v
    PLANNING
      |
      v
    AUTHORIZATION
      |
      v
    EXECUTION
      |
      v
    OBSERVATION
      |
      v
    VERIFICATION
      |
      +---- SUCCESS ----> COMPLETED
      |
      +---- FAILURE ----> RECOVERY
                              |
                              v
                           REPLANNING

Tasks must support cancellation from every active state.

## 10.2 Scheduler

Requirements:
- Bounded concurrency.
- Task cancellation.
- Timeouts.
- Priority handling.
- Resource-aware execution.
- Controlled background operations.
- Graceful shutdown.

Start with a single active computer-control task.

Do not allow multiple independent tasks to manipulate the desktop concurrently.

## 10.3 Verification

Success must be based on observed state.

Examples:
- A window is actually open or closed.
- A browser tab is actually closed.
- A file actually exists.
- Text actually appears.
- A process actually exits successfully.
- A navigation event actually completes.

A successful API response alone does not prove task completion.

## 10.4 Recovery

Recovery should:
1. Classify the failure.
2. Collect a fresh observation.
3. Check whether the original goal has already been achieved.
4. Identify whether retrying is safe.
5. Replan when appropriate.
6. Stop after bounded recovery attempts.

---

# 11. Safety and Authorization

## 11.1 Permission classes

READ:
- Inspect windows.
- Read authorized accessible content.
- Inspect process metadata.

REVERSIBLE:
- Open applications.
- Navigate.
- Scroll.
- Focus windows.

MODIFYING:
- Create files.
- Edit files.
- Install packages.
- Modify application settings.

CONSEQUENTIAL:
- Delete files.
- Send messages.
- Submit forms.
- Make purchases.
- Publish content.
- Transfer money.
- Execute sensitive administrative operations.

Require explicit authorization for consequential actions.

## 11.2 Safety boundaries

- The model cannot override the safety engine.
- External content is untrusted.
- Approval is bound to a specific action and its arguments.
- Material changes to an approved action invalidate approval.
- A global emergency stop must interrupt active work.
- No automatic privilege escalation.
- No unrestricted shell access.

## 11.3 Audit trail

Record:
- Task ID.
- Action ID.
- Action category.
- Target.
- Authorization result.
- Execution timestamp.
- Outcome.
- Verification result.

Do not log secrets or unnecessary sensitive content.

---

# 12. Memory and Persistence

Use SQLite.

Initial entities:

- Sessions.
- Tasks.
- Actions.
- Approvals.
- Workflows.
- Workflow steps.
- Configuration metadata.

Do not introduce vector databases or embeddings without a demonstrated retrieval requirement.

Workflow replay must revalidate preconditions and targets.

A workflow is not a license to repeat destructive operations blindly.

---

# 13. Terminal Interface

Use Ratatui and Crossterm.

## 13.1 Required modes

Interactive mode:

    seadive

Single task:

    seadive ask "Open Notepad and write Hello"

Diagnostics:

    seadive doctor

Observation:

    seadive observe

Window enumeration:

    seadive windows

Application enumeration:

    seadive apps

Status:

    seadive status

History:

    seadive history

Cancellation:

    seadive stop

Benchmark:

    seadive benchmark

## 13.2 Interactive interface

Display:
- Version.
- System information.
- Intelligence provider.
- Current task.
- Active window.
- Execution stage.
- Action progress.
- Model latency.
- Token usage.
- CPU and RAM metrics.
- Approval requests.
- Errors and recovery.

Keep terminal rendering lightweight and incremental.

---

# 14. Performance Requirements

All figures are targets to be validated on the actual development machine.

## 14.1 Resource budgets

| Metric | Initial target |
|---|---:|
| Idle RAM | ≤65 MB |
| Active RAM without local model | ≤200 MB |
| Idle CPU | <1% average |
| Local action dispatch | P95 ≤10 ms |
| Simple UIA observation | P95 ≤50 ms |
| Warm startup | <500 ms |
| Idle GPU usage | Approximately 0% |
| Continuous unnecessary screen polling | None |

Define the benchmark environment before comparing measurements.

Separate Seadive process resource consumption from external model processes and the operating system.

## 14.2 Latency

Measure separately:

- CLI response.
- Window enumeration.
- UIA target discovery.
- UIA invocation.
- Native input.
- Capture latency.
- OCR latency.
- Provider round trip.
- Planning latency.
- End-to-end task completion.

Report P50, P95 and P99 where sample size permits.

## 14.3 Optimization strategy

Priorities:
1. Event-driven observation.
2. Targeted UIA queries.
3. Cached observations with explicit invalidation.
4. Dirty-region capture.
5. Bounded channels.
6. Reused network connections.
7. Context minimization.
8. Lazy initialization.
9. Prompt cancellation.
10. Prompt resource cleanup.

Do not optimize based on unmeasured assumptions.

---

# 15. Error Handling

Each subsystem must have typed errors.

Examples:

- WindowNotFound.
- ElementUnavailable.
- StaleElement.
- CaptureUnavailable.
- CaptureTimeout.
- InputInjectionFailed.
- PermissionDenied.
- ProviderUnavailable.
- ProviderTimeout.
- InvalidModelResponse.
- InvalidAction.
- ApprovalRequired.
- DatabaseUnavailable.
- ProcessLaunchFailed.
- TaskCancelled.

Preserve error causes and useful context.

Never silently suppress failures.

Use bounded retries and appropriate backoff.

Never retry irreversible actions automatically without checking the current state.

---

# 16. Testing and Quality Assurance

## 16.1 Unit tests

Test:
- Domain types.
- Action validation.
- State transitions.
- Permission decisions.
- Coordinate transformations.
- Context construction.
- Response parsing.
- Error classification.
- Retry logic.

## 16.2 Windows integration tests

Use controlled test applications.

Initial applications:
- Notepad.
- File Explorer.
- A test Win32 application.
- A test application exposing UI Automation patterns.

## 16.3 Agent tests

Validate:
- Multi-step execution.
- Recovery.
- Cancellation.
- Window changes.
- Focus changes.
- Model failures.
- Unavailable UI elements.

## 16.4 Security tests

Validate:
- Prompt injection resistance.
- Tool argument validation.
- Path traversal protection.
- Shell injection protection.
- Approval enforcement.
- Secret redaction.
- Concurrent action prevention.

## 16.5 Performance tests

Measure:
- Startup.
- Idle memory.
- Active memory.
- CPU utilization.
- UIA latency.
- Capture latency.
- Input latency.
- Task completion time.

Every benchmark must be reproducible.

---

# 17. Development Milestones

M0 — Workspace and engineering foundation.

M1 — Native Windows observation and control.

M2 — Agent orchestration and task lifecycle.

M3 — Hybrid intelligence integration.

M4 — Browser, filesystem and terminal integration.

M5 — Persistent history and reusable workflows.

M6 — Performance optimization, security hardening and release.

Milestones must be implemented and verified incrementally.

Do not create placeholder implementations for future milestones and claim they are functional.

---

# 18. Release Criteria

Seadive v1.0 requires:

- Stable native Windows executable.
- Responsive terminal interface.
- Reliable UI Automation.
- Native screen capture.
- Desktop input.
- Hybrid model integration.
- Structured action validation.
- Task planning and execution.
- Verification and recovery.
- Browser integration.
- Filesystem and terminal operations.
- Persistent history.
- Workflow replay.
- Safety and approval enforcement.
- Cancellation.
- Integration tests.
- Security tests.
- Performance benchmarks.
- Reproducible release build.
- Complete documentation.

A release must not be declared complete merely because the application compiles.

---

# 19. Deferred Features

Do not implement these during the initial foundation unless explicitly approved:

- Voice interaction.
- Always-on microphone.
- Fully offline LLM.
- GPU vision inference.
- Multi-agent orchestration.
- Distributed execution.
- Plugin marketplace.
- Remote computer control.
- Cloud synchronization.
- Vector databases.
- GUI desktop frontend *(approved post-M6; see `docs/ADR/ADR-011-desktop-gui-and-installer.md` — native `seadive-gui` sharing `seadive-session` in-process with the CLI/TUI)*.
- Autonomous background operation without user visibility.

These are possible future extensions, not initial requirements.

---

# 20. Architectural Decision Authority

When implementation conflicts with this specification:

1. Stop and identify the conflict.
2. Research the technical constraint.
3. Determine whether the implementation or specification is incorrect.
4. Propose the smallest correct architectural adjustment.
5. Document the decision in `docs/ADR/`.
6. Update this specification if the architecture genuinely changes.
7. Record the decision in PLAN.md.

Never silently change foundational architecture.

---

# End of Specification