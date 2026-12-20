# Seadive v0.1.4

Release **v0.1.4** introduces a shared Windows DPAPI-encrypted multi-key store
with automatic API key failover across GUI and CLI, deterministic close fast
paths (`CloseTab`, `CloseWindow`, `CloseApp`), stronger steering/loop guards,
and CI test stability fixes.

## What's new in v0.1.4

- **Shared DPAPI-encrypted multi-key store (`keys.dpapi`):** Moves provider API
  keys into a local Windows DPAPI-encrypted file beside `config.toml`, shared
  by both the desktop GUI and CLI. Each provider now supports multiple named
  keys with masked display hints, enable/disable toggles, priority reordering,
  renaming, deletion, and a guard preventing disabling the last enabled key.
  - **GUI:** Updated Providers view and onboarding with full multi-key
    management controls (toggle switches, reorder arrows, inline rename,
    add/delete, and last-enabled-key warning modal).
  - **CLI:** Added `seadive credentials list`, `add-stdin`, `rename`, `enable`,
    `disable`, `move`, and per-ID `delete`, plus updated `status` and
    `set-stdin --name`.
- **Automatic API key failover:** Automatically rotates to the next enabled API
  key in priority order on HTTP `401`/`403`/`402`, retryable rate-limit or
  server errors, and quota/billing/invalid-key error payloads before retrying
  an exhausted key.
- **Deterministic close fast paths & bare app detection:** Adds `CloseTab`,
  `CloseWindow`, and `CloseApp` fast paths backed by direct loopback CDP
  `/json/close/{target_id}` and polite Win32 `WM_CLOSE`, broader close-intent
  detection (`turn off`, `shut off`, `end task`, `kill`), leading-negation
  guards (prevents accidental fast paths on `"don't open..."` / `"do not..."`),
  and bare app candidate matching.
- **Steering reset, duplicate-step guard & submit confirmation:** Mid-flight
  steering with a new goal resets per-goal loop state cleanly (with
  `pending_steer_ack` tracking), blocks duplicate launches/navigations/sent
  messages, and checks message submission before completing.
- **CI test stability:** Serializes parallel notch window tests and polls
  `WindowFromPoint` for hit-test settling on loaded Windows runners.

## Download assets

The GitHub Release publishes:

- `SeadiveSetup.exe` — per-user installer for both applications
- `seadive-portable.zip` — portable bundle with both executables and documentation
- `seadive.exe` — standalone CLI/TUI
- `seadive-gui.exe` — standalone desktop GUI
- `SHA256SUMS.txt` — SHA-256 checksums for the release assets

## Platform and notes

- Target platform: Windows 10 (1903+) / Windows 11 x64 (compatible with Intel,
  AMD, and Windows ARM64 x64 emulation) with Microsoft Visual C++ 2015–2022
  Redistributable (x64).
- API keys stored in `keys.dpapi` are encrypted for the current Windows user
  account via DPAPI (`CryptProtectData`); they are never written to
  `config.toml` or printed in full by the UI/CLI.
- Desktop GUI uses `eframe/wgpu` (preferring DirectX 12 integrated GPU, then
  discrete DX12, Vulkan, GL, and WARP) and automatically falls back to `glow`
  (OpenGL) if needed (`SEADIVE_GUI_RENDERER=wgpu|glow` overrides).
- The Moonshine speech model is downloaded separately on demand via `F3`
  Settings (`seadive voice download`); it is not bundled with the executables.
- Review the repository's [safety and privacy guidance](https://github.com/Biki-hacker/seadive#safety-and-privacy)
  before enabling automated actions or sending context to a remote provider.

For source-build requirements and verification commands, see the
[README](https://github.com/Biki-hacker/seadive#build-from-source) and
[contributor guide](https://github.com/Biki-hacker/seadive/blob/main/CONTRIBUTING.md).
