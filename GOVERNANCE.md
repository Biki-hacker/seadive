# Seadive Governance

Seadive is currently maintained by its creator (**Souvik Dhara**, `@Biki-hacker`) on Windows 11 x64. This document explains how changes are reviewed, where contributors help most, and which invariants stay protected.

## Review and merge model

- **Focused changes:** Small bug fixes, Windows compatibility fixes, tests, benchmark scripts, and documentation updates are reviewed and merged directly via pull request against `main`.
- **Large or safety-sensitive changes:** Before investing in a large feature PR—especially changes touching `seadive-safety`, `seadive-agent/src/system.rs`, `seadive-browser`, `seadive-windows` input/COM/DPAPI code, `seadive-session/src/updater.rs`, or new workspace dependencies—open an issue first to align on design and scope.
- **Verification bar:** Every code PR must pass `scripts/check.ps1` (`cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`) and `scripts/test.ps1`, preserve `unsafe_code = "deny"` where not strictly required for Win32 FFI, and include regression tests for safety or denial paths.
- **AI-assisted contributions:** Welcome under the exact same review and verification bar. Contributors are responsible for understanding, testing, and accurately reporting what was verified versus unverified (see [`AGENT.md`](AGENT.md)).

## Where collaborators help most

- **Multi-monitor & mixed-DPI Windows:** Validating coordinate math, DXGI/WGC capture, UIA trees, and overlays across 100%–200% scaling and GPU vendors (Intel, AMD, NVIDIA, WARP).
- **Safety & privacy hardening:** Password-field detection/blackout, physical takeover guards, supply-chain CI checks, and security regression tests.
- **Provider & browser compatibility:** Testing OpenAI-compatible gateways, local servers (Ollama/LM Studio), and Chromium CDP workflows.
- **Accessibility & documentation:** Screen-reader testing (NVDA/Narrator), clearer onboarding guides, and real-world reproducible bug reports.

## Roles

- **Contributors:** Anyone submitting issues, hardware test reports, reviews, documentation, or pull requests.
- **Repository owner (`@Biki-hacker`):** Holds final authority over `main`, release tagging/publishing, licensing (`Apache-2.0`), security triage, and core safety invariants (`confirm` default, filesystem scope, loopback CDP, no unrestricted shell).

## Reporting issues and vulnerabilities

- Bugs and feature proposals: [GitHub Issues](https://github.com/Biki-hacker/seadive/issues).
- Security vulnerabilities: follow [`SECURITY.md`](SECURITY.md) privately; never post exploit details or secrets in public threads.
