# Seadive v0.1.9

Release **v0.1.9** adds local component status and on-demand downloads to the
CLI/TUI (`seadive ui`) Setup Wizard and Settings modal, adds matching
descriptive subtexts to the Desktop GUI Setup Wizard, and adds an uninstall
confirmation dialog letting users keep or permanently remove their local data.

## What's new in v0.1.9

- **CLI/TUI local components (`seadive-cli`):**
  - Adds a **Local Components** section to Step 3 of the `seadive ui` Setup
    Wizard (`[F1]` / `--setup`) showing **Windows OCR** (built-in), **Moonshine
    Medium STT** (`~257 MiB` download), and **Icon Detection ONNX** (`~3 MiB`
    download), with descriptive subtexts matching the GUI and keyboard
    navigation (`Tab`/`Up`/`Down` + `Enter`/`Space` to download without
    modifying form fields).
  - Adds **Windows OCR** (`Built-in (no download)`) and **Icon Detection ONNX**
    (status + `Enter` to download) to `[F3] Settings` directly below
    **Moonshine STT (CPU)**, with row-specific descriptions in the modal footer.
  - Handles asynchronous `OmniParser-icon_detect` download completion via
    `TuiUpdateEvent::IconDetectFinished`, refreshing installed status when
    opening Setup Wizard or Settings.
- **Desktop GUI Setup Wizard (`seadive-gui`):**
  - Updates all three local component rows (`Windows OCR`, `Moonshine Medium
    STT`, and `Icon Detection ONNX`) in the Setup Wizard to use the consistent
    `settings_row` layout with short subtexts explaining each component's role.
- **Uninstaller user-data choice (`scripts/installer/seadive.iss`):**
  - Adds a `SuppressibleTaskDialogMsgBox` confirmation on uninstall when
    `%APPDATA%\Seadive` or `%LOCALAPPDATA%\Seadive` exists, letting users either
    **Keep user data (recommended, safe default for silent uninstalls)** or
    **Delete everything** (removing `config.toml`, `gui-prefs.json`,
    `keys.dpapi`, `seadive.db*`, downloaded models, `hw_profile.json`,
    `chrome-profile`, `bench-sandbox`, and `gui-crash.log`). Reports an error if
    any directory cannot be deleted because a file is still in use.
- **Tests:**
  - Adds TUI unit tests verifying `[F3] Settings` row listing/index shifts and
    Setup Wizard Step 3 local component rendering and typing guards.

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
- Both the Moonshine speech model (`~257 MiB`) and the `OmniParser-icon_detect`
  ONNX model (`~3.08 MiB`) are downloaded on demand via the Setup Wizard,
  Settings, or `seadive voice download` / `seadive vision download`; neither is
  bundled with the executables.
- Review the repository's [safety and privacy guidance](https://github.com/Biki-hacker/seadive#safety-and-privacy)
  before enabling automated actions or sending context to a remote provider.

For source-build requirements and verification commands, see the
[README](https://github.com/Biki-hacker/seadive#build-from-source) and
[contributor guide](https://github.com/Biki-hacker/seadive/blob/main/CONTRIBUTING.md).
