# Contributing to Seadive

Thanks for your interest in improving Seadive. Because Seadive can interact with
a real desktop, correctness, user consent, and Windows compatibility are
first-class requirements.

## Before you start

- Search existing issues and pull requests before opening a new one.
- For a large change, open an issue first to agree on scope and approach.
- Use a short-lived branch from `main`; there is no permanent `develop` branch.
- Keep each pull request focused and include the reason for the change.

## Development environment

Seadive targets Windows 11 x64 and uses the MSVC Rust toolchain configured in
[`rust-toolchain.toml`](rust-toolchain.toml). Building from source also requires
Visual Studio 2022 Build Tools with **Desktop development with C++** and the
Windows 11 SDK.

```powershell
git clone https://github.com/Biki-hacker/seadive.git
Set-Location seadive
cargo build --workspace
```

## Verification

Before submitting a pull request, run:

```powershell
.\scripts\check.ps1
.\scripts\test.ps1
```

For release-profile changes, also run:

```powershell
cargo build --release --workspace
```

Some integration tests are Windows-specific. Live provider, microphone, model,
or interactive desktop tests may require credentials or hardware and are
intentionally gated; do not add real credentials or personal screenshots to
tests or commits.

## Safety-sensitive changes

For changes affecting desktop input, filesystem/process access, browser control,
credentials, model context, approvals, or cancellation:

- Explain the security and privacy implications in the pull request.
- Preserve validation and authorization independently of model output.
- Keep consequential actions reviewable and cancellation responsive.
- Add regression tests for denial, invalid input, and failure paths.
- Do not broaden protected filesystem or network boundaries without a documented
  reason and tests.

## Pull request checklist

- [ ] The change is focused and its behavior is described.
- [ ] Relevant tests and `.\scripts\check.ps1` pass.
- [ ] Documentation and examples are updated where needed.
- [ ] No secrets, local databases, build artifacts, or personal screenshots are included.
- [ ] Safety and privacy impact is documented for relevant changes.

By submitting a contribution, you agree that it is offered under the project's
[Apache License 2.0](LICENSE), unless you clearly state otherwise.

## Maintainer releases

Create a `vX.Y.Z` tag only after updating the workspace version and
[`docs/RELEASE_NOTES.md`](docs/RELEASE_NOTES.md). The
[`Release` workflow](.github/workflows/release.yml) checks the tag against the
workspace version, runs checks and tests, builds the Windows CLI/GUI and
installer, creates a portable bundle and checksums, and publishes the GitHub
Release. Generated files in `dist\` are intentionally ignored by Git.
