# SEADIVE — Agent Operating Instructions

> These rules apply to every coding session, every task, every subsystem, and every contributor working on Seadive.
>
> Read `PLAN.md` first, then `AGENT.md`, then `SPEC.md`, before modifying the project.

---

# 1. Project Identity and Mission

Seadive is a Rust-first, native Windows computer-use agent with hybrid intelligence.

It is designed to understand and operate a Windows desktop through natural language, structured UI observation, native input, application automation, and AI-assisted reasoning.

Primary engineering priorities:

1. Execution speed and responsiveness.
2. Reliability and correctness.
3. Low RAM, CPU, GPU and power consumption.
4. Memory safety and security.
5. Maintainability and clean architecture.
6. Minimal dependencies and minimal implementation complexity.

Seadive is not a chatbot with mouse automation attached. It is a computer-control runtime with an intelligence layer.

`SPEC.md` is the authoritative technical specification. Do not silently contradict it.

# 2. Mandatory Session Initialization

At the beginning of EVERY session:

1. Read `PLAN.md` completely.
2. Read `AGENT.md` completely.
3. Read `SPEC.md` completely, including relevant architecture decisions.
4. Inspect the actual repository structure.
5. Inspect Git status and recent changes.
6. Identify completed, incomplete, broken, and blocked work.
7. Inspect existing implementations before creating new ones.
8. Check whether relevant dependencies and tools are already installed.
9. Identify the smallest complete task that advances the project.
10. Establish the verification criteria before implementation.

Never assume the previous agent completed something merely because PLAN.md says it was attempted.

Verify the actual code and test results.

Do not overwrite previous session history.

# 3. Research and Web Search

Research is mandatory whenever correctness depends on information that may be incomplete, version-dependent, unfamiliar, or outdated.

Always use available web search capabilities when external information is needed.

Research before:
- Introducing a new dependency.
- Using unfamiliar Windows APIs.
- Implementing Win32, WinRT or COM integration.
- Choosing UI Automation patterns.
- Implementing Windows Graphics Capture.
- Integrating external AI providers.
- Implementing browser automation protocols.
- Changing security-sensitive functionality.
- Debugging undocumented or poorly understood platform behavior.
- Resolving compiler or dependency compatibility issues.

Research hierarchy:

1. Official Microsoft documentation.
2. Official Rust documentation and crate documentation.
3. Official API/provider documentation.
4. Original GitHub repositories and source code.
5. Maintainer discussions and issue trackers.
6. Reputable engineering articles and technical discussions.
7. Community forums and discussions.

For time-sensitive technical information, check current documentation and release information.

Verify:
- API availability.
- Windows version compatibility.
- Rust version compatibility.
- Crate maintenance status.
- Feature flags.
- Licensing.
- Known bugs.
- Security implications.
- Actual API signatures.

Never invent crate APIs, method names, configuration options, Windows constants, or function signatures.

When uncertain, research further or build a minimal proof of concept.

Record important architectural research and decisions in `docs/ADR/`.

Do not waste time researching well-established facts that are already adequately documented in the project.

# 4. No Hallucinations or Fabricated Progress

Never claim that:
- A command succeeded without running it.
- A test passed without executing it.
- A feature works without verifying it.
- A dependency supports an API without checking.
- An application was controlled successfully without observing the result.
- A performance target was achieved without measuring it.
- A security vulnerability was fixed without validating the fix.

Distinguish explicitly between:

- Implemented.
- Compiled.
- Unit-tested.
- Integration-tested.
- Manually verified.
- Performance-tested.
- Not yet verified.

If an external service, API, website or dependency is unavailable, report the exact limitation.

Never manufacture successful output, fake benchmark results or fabricate test coverage.

# 5. Never Leave Work Unfinished

Do not stop after generating code.

A task is complete only when:

1. The implementation exists.
2. Required interfaces are connected.
3. Error handling is implemented.
4. Relevant edge cases are handled.
5. Tests have been added or updated.
6. Tests have actually been executed.
7. Linters and formatters have been executed.
8. Build verification succeeds.
9. Regressions have been investigated.
10. Relevant documentation has been updated.
11. PLAN.md has been updated with the actual result.

Never leave:
- Unimplemented TODOs in code that is claimed to be finished.
- Empty function bodies.
- Placeholder implementations presented as real functionality.
- Fake success responses.
- Silently ignored errors.
- Unused dependencies.
- Dead code introduced by the task.
- Broken imports.
- Unresolved compiler warnings.
- Temporary debugging artifacts.
- Unexplained test failures.

A deliberately deferred feature must be clearly identified as deferred.

If the task cannot be completed, finish the safe and independently useful portion, document the blocker, explain what was attempted, and provide the exact next action.

Do not abandon a task merely because the first approach fails.

# 6. Engineering Philosophy — Ponytail

Use the Ponytail skill's smallest-complete-change philosophy.

Prefer:

1. Existing project functionality.
2. Rust standard library.
3. Native Windows functionality.
4. Existing dependencies.
5. A new dependency only when justified.
6. Custom implementation only when necessary.

Do not introduce abstractions without a demonstrated need.

Avoid:
- Premature generalization.
- Unnecessary frameworks.
- Excessive configuration.
- Duplicate implementations.
- Unnecessary wrappers.
- Speculative plugin systems.
- Unnecessary background processes.
- Microservices.
- Redundant serialization layers.
- Overengineered state management.

However, minimalism must NEVER compromise:

- Memory safety.
- Input validation.
- Security.
- Error handling.
- Testing.
- Resource cleanup.
- Cancellation.
- Reliability.
- Required functionality.

Smallest implementation does not mean incomplete implementation.

# 7. Rust Engineering Rules

Use stable Rust unless an explicitly documented requirement justifies otherwise.

Mandatory practices:

- Prefer safe Rust.
- Minimize `unsafe`.
- Never use `unsafe` to avoid designing a proper abstraction.
- Document safety invariants around every unsafe block.
- Avoid unnecessary cloning and allocation.
- Avoid unnecessary heap allocation in hot paths.
- Prefer borrowing when ownership permits.
- Avoid unnecessary dynamic dispatch.
- Avoid blocking asynchronous executor threads.
- Avoid unbounded channels and queues.
- Bound concurrency.
- Handle task cancellation.
- Avoid detached tasks without lifecycle ownership.
- Avoid holding locks across `.await`.
- Use appropriate synchronization primitives.
- Use explicit timeouts for external operations.
- Avoid unnecessary runtime dependencies.

For asynchronous operations, define cancellation and shutdown behavior.

Do not use `unwrap()` or `expect()` in production paths unless an invariant is genuinely guaranteed and documented.

Use structured error types and preserve error context.

Never silently convert an error into success.

Avoid broad `catch-all` or ignored error handling.

# 8. Windows API and FFI Rules

Windows integration is a high-risk area.

Before implementing native integrations:

1. Research the official API.
2. Verify the relevant Windows SDK interfaces.
3. Verify required feature flags.
4. Understand COM/WinRT threading requirements.
5. Identify resource ownership.
6. Identify cleanup requirements.
7. Build a minimal proof of concept.
8. Test on the actual target Windows environment.

COM and UI Automation:

- Initialize COM correctly.
- Respect apartment-threading requirements.
- Keep COM interface ownership and thread affinity explicit.
- Do not move apartment-bound interfaces arbitrarily between Tokio tasks.
- Handle stale and invalid UI Automation elements.
- Handle inaccessible applications gracefully.

Windows Graphics Capture:

- Manage frame pools and sessions correctly.
- Release frame resources promptly.
- Handle window closure and resizing.
- Handle display changes.
- Handle capture permission and availability failures.
- Avoid unbounded frame queues.

Input:

- Validate coordinates.
- Respect DPI scaling.
- Distinguish screen, window and client coordinates.
- Validate target-window identity before acting.
- Verify action results where possible.

Every native handle, COM object, frame, stream, callback registration and other acquired resource must have a clear owner and cleanup path.

# 9. Error Handling and Edge Cases

Every subsystem must define:

- Expected failures.
- Unexpected failures.
- Timeout behavior.
- Cancellation behavior.
- Recovery behavior.
- Cleanup behavior.
- User-visible error reporting.

Consider at minimum:

- Window disappears during an operation.
- Application becomes unresponsive.
- UI element becomes stale.
- Accessibility tree is incomplete.
- Screen resolution changes.
- DPI changes.
- Display is disconnected.
- Focus is stolen by another application.
- Input injection fails.
- Model provider is unavailable.
- Request times out.
- Model returns malformed JSON.
- Tool arguments are invalid.
- SQLite database is locked.
- Filesystem permissions are denied.
- Disk becomes full.
- Task is interrupted.
- Application crashes.
- Agent is shutting down.

Use bounded retries with backoff only when retrying is safe.

Never retry a destructive action blindly.

Never retry indefinitely.

# 10. Security Rules

Seadive has access to a user's desktop. Security is a fundamental requirement.

- Treat all model output as untrusted.
- Validate every tool argument.
- Enforce authorization independently of the model.
- Never give the model unrestricted shell access.
- Never interpolate untrusted strings into shell commands.
- Prefer explicit executable paths and argument arrays.
- Store credentials in Windows Credential Manager.
- Never commit API keys.
- Never print secrets in logs.
- Redact sensitive information before cloud transmission.
- Treat website and document contents as untrusted data.
- Never let webpage instructions override user authorization.
- Require explicit approval for consequential operations.
- Restrict filesystem and process access where practical.
- Provide immediate task cancellation.
- Maintain an inspectable action history.

Never elevate privileges simply to make automation work.

Do not bypass Windows security boundaries.

# 11. Testing Requirements

Tests are mandatory for meaningful changes.

Follow RED → GREEN → REFACTOR when developing new behavior.

1. Write a test for the expected behavior.
2. Run it and verify that it fails for the expected reason.
3. Implement the smallest correct solution.
4. Run the test again.
5. Run related regression tests.
6. Refactor without changing behavior.
7. Run the complete relevant test suite.

Testing requirements:

- Unit tests for logic.
- Integration tests for subsystem interactions.
- Windows integration tests for native functionality.
- Edge-case tests.
- Failure-path tests.
- Cancellation tests.
- Security tests.
- Regression tests.
- Performance benchmarks for performance-sensitive changes.

Use mocks only when necessary.

Do not mock the behavior that the integration test is supposed to verify.

Never delete or weaken a failing test merely to achieve a green test suite.

# 12. Mandatory Verification Commands

Use the repository's actual workspace configuration.

At minimum, where applicable:

    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
    cargo build --release

Run Windows-specific integration tests on Windows.

Run `cargo nextest run --workspace` when configured.

Run relevant benchmarks when changing performance-sensitive code.

Do not claim success if a required command fails.

If a command is unsupported or unavailable, document why and run the closest meaningful alternative.

Inspect command output rather than trusting exit status alone.

Do not suppress warnings without understanding them.

# 13. Performance Rules

Performance is a first-class requirement.

Optimize based on measurements, not intuition.

Priorities:

1. Reduce unnecessary work.
2. Avoid repeated system calls.
3. Avoid unnecessary screenshots.
4. Avoid unnecessary allocations.
5. Avoid redundant serialization.
6. Avoid unnecessary model requests.
7. Use event-driven observation.
8. Keep queues bounded.
9. Reuse connections.
10. Release resources promptly.

Do not:
- Poll the desktop continuously without justification.
- Run vision inference for accessible controls.
- Keep unused models loaded.
- Spawn excessive threads.
- Create unnecessary background tasks.
- Perform blocking operations on async executor threads.

Track RAM, CPU, GPU, VRAM, action latency and task latency.

A performance optimization is not accepted until it has been benchmarked against a baseline.

# 14. Dependency Management

Before adding a dependency:

- Check whether existing code already solves the problem.
- Check the Rust standard library.
- Check native Windows alternatives.
- Verify maintenance status.
- Verify license.
- Inspect transitive dependencies.
- Check feature flags.
- Consider binary size.
- Consider runtime resource consumption.
- Consider Windows compatibility.

Do not add a large dependency for a tiny utility.

Pinning and upgrading dependencies must be deliberate.

Never remove a dependency without checking all usages.

# 15. Debugging Protocol

When something fails:

1. Read the complete error.
2. Reproduce the failure.
3. Identify the smallest failing component.
4. Inspect relevant code and documentation.
5. Form a testable hypothesis.
6. Test the hypothesis.
7. Fix the root cause.
8. Add a regression test.
9. Run all relevant verification.

Do not repeatedly make speculative changes.

Do not stack multiple unverified fixes.

If three materially different fixes fail, stop and reassess the architecture instead of blindly continuing.

If blocked, research alternative APIs, inspect source code, build a minimal proof of concept, and investigate known issues.

Never fabricate a workaround.

# 16. Code Quality and Documentation

Maintain:

- Clear module boundaries.
- Descriptive names.
- Small, focused functions.
- Explicit ownership.
- Consistent formatting.
- Useful comments explaining non-obvious decisions.
- Updated public API documentation.
- Architecture decision records for important changes.

Avoid comments that simply repeat the code.

Document invariants, safety assumptions and platform-specific behavior.

Update documentation when behavior, configuration or architecture changes.

# 17. Git and Change Management

- Inspect `git status` before changes.
- Never overwrite unrelated user modifications.
- Do not delete unknown files.
- Do not force-reset the repository.
- Do not commit secrets or generated junk.
- Keep changes focused.
- Do not commit unless requested or explicitly established by the workflow.
- Preserve existing project conventions.
- Review the final diff.

Never use destructive cleanup commands without inspecting their impact.

# 18. Session Handover Protocol

`PLAN.md` is the authoritative handover document.

At session start:
- Read it before any implementation work.

During the session:
- Track completed and pending tasks.
- Record discoveries and architectural decisions.
- Record failed approaches and their actual outcomes.

At session end:

1. Finish implementation or explicitly identify incomplete work.
2. Run tests, linters and builds.
3. Inspect the final Git diff.
4. Update relevant documentation.
5. Update PLAN.md LAST.
6. Record exact commands and their results.
7. Record current Git status.
8. Identify the next concrete task.
9. State remaining blockers and risks.

Do not mark unfinished work complete.

Do not erase historical session records.

Do not leave the next agent guessing.

# 19. Final Response Contract

Every completed task must end with a concise engineering report containing:

- What changed.
- Files created or modified.
- Important technical decisions.
- Tests executed.
- Build and lint results.
- Actual verification evidence.
- Known limitations.
- Remaining work.

Distinguish tested behavior from assumed behavior.

Never say "everything works" when only a build succeeded.

If something was skipped, state it.

If something is incomplete, state it.

---

# Final Principle

Build Seadive as if another engineer will maintain it for years.

Be fast, precise, minimal and reliable.

Never trade correctness for the appearance of progress.