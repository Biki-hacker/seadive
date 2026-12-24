---
name: seadive
description: Operate and diagnose Seadive, a native Windows computer-use CLI/TUI/GUI runtime built in Rust. Use when asked to check Seadive readiness, configure providers, inspect windows, preview plans with --dry-run, or run supervised Windows desktop tasks.
---

# Seadive Agent Skill

Seadive is a **native Windows 10/11 x64 computer-use runtime** (`seadive.exe` and `seadive-gui.exe`). It does **not** currently ship an MCP server (`seadive mcp` does not exist); drive it through its CLI subcommands and JSON output.

## Safety rules (mandatory)

1. **Always preview first** with `seadive ask "<instruction>" --dry-run --json` before executing desktop actions.
2. **Keep `confirm` as default.** Never pass `--mode full-auto` unless the user explicitly asks for unattended execution and understands the consequences.
3. **Never write API keys into `config.toml`, logs, commits, or command history.** Runtime keys are stored DPAPI-encrypted in `%APPDATA%\Seadive\keys.dpapi` (managed via `seadive credentials`, `seadive ui`, or `seadive-gui.exe`).
4. **Loopback CDP only:** `--cdp-port` attaches only to `127.0.0.1` / `localhost` / `[::1]`. Pass `--cdp-port 0` to disable browser automation.
5. **Respect stop controls:** Double-tap `Esc` (`600 ms`) or press `F5` in the TUI / `Ctrl+Alt+S` on the Hands-Free notch / **Cancel** in the GUI to halt a task.
6. **Do not claim unsupported features:** Seadive is Windows-only, turn-based (no Gemini Live/OpenAI Realtime), English-only UI and local STT (Moonshine), and has no built-in screen recording or MCP server.

## Quick inspection (local, zero LLM calls)

```powershell
seadive --version
seadive doctor --json
seadive windows --json
seadive observe --capture --json
seadive benchmark --iterations 10 --json
seadive history --limit 10 --json
seadive workflow list --json
seadive voice status --json
seadive vision status --json
```

## Install from release

Download verified Windows x64 assets from https://github.com/Biki-hacker/seadive/releases/latest (`SeadiveSetup.exe`, `seadive-portable.zip`, `seadive.exe`, `seadive-gui.exe`) and verify SHA-256 against `SHA256SUMS.txt` before running. Binaries are currently unsigned.

## Provider configuration

```powershell
seadive provider list
seadive provider models openai
seadive provider use openai --model "<model-id>"
# Local no-auth OpenAI-compatible example:
seadive provider add "LM Studio" --base-url http://localhost:1234/v1 --no-auth --use
```

Note: Remote custom providers require `https://`. Plain `http://` is permitted only for `localhost`, `127.0.0.1`, or `[::1]`.

## Running a task

```powershell
# 1. Dry-run plan preview (no desktop input executed)
seadive ask "Open Notepad" --dry-run --json

# 2. Supervised run (default confirm mode)
seadive ask "Open Notepad" --mode confirm

# 3. Non-mutating visual walkthrough
seadive ask "Show me how to find Downloads" --mode guide
```

## Reference docs

- [`README.md`](README.md) — overview, downloads, quick start
- [`SECURITY.md`](SECURITY.md) — outbound data matrix, local storage, OWASP Agentic mapping, honest limits
- [`PRODUCT.md`](PRODUCT.md) — numbered invariants and CLI/GUI matrix
- [`AGENTS.md`](AGENTS.md) / [`AGENT.md`](AGENT.md) — contributor engineering rules
