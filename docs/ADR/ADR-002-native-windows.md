# ADR-002: Native Windows Integration

- **Status:** Accepted
- **Milestone:** M0 (validated in M1)

## Context

Desktop observation and actuation on Windows 11 require direct access to window management, Microsoft UI Automation, Graphics Capture, OCR, SendInput, and Windows Credential Manager.

## Decision

Target Windows 11 x64 directly via `windows-rs` with feature-gated Win32, WinRT, and COM bindings rather than cross-platform GUI/automation wrappers.

## Consequences

- Minimal runtime overhead and full access to Windows accessibility and capture APIs.
- Platform-specific code must be isolated from `seadive-core` and respect COM apartment threading rules.
