export const REPO_URL = 'https://github.com/Biki-hacker/seadive';
export const RELEASES_LATEST_URL = `${REPO_URL}/releases/latest`;
export const CURRENT_VERSION = 'v0.1.9';

export const RELEASE_ASSETS = [
  {
    id: 'installer',
    name: 'SeadiveSetup.exe',
    label: 'Windows Installer',
    desc: 'Per-user setup with Start Menu shortcuts & optional CLI PATH. No admin required.',
    badge: 'Recommended',
    url: `${RELEASES_LATEST_URL}/download/SeadiveSetup.exe`,
  },
  {
    id: 'gui',
    name: 'seadive-gui.exe',
    label: 'Desktop App',
    desc: 'Standalone native GUI (wgpu DirectX 12 with automatic glow OpenGL fallback).',
    badge: 'Standalone',
    url: `${RELEASES_LATEST_URL}/download/seadive-gui.exe`,
  },
  {
    id: 'cli',
    name: 'seadive.exe',
    label: 'CLI & Terminal UI',
    desc: '15 subcommands plus the interactive Ratatui dashboard (seadive ui).',
    badge: 'Power user',
    url: `${RELEASES_LATEST_URL}/download/seadive.exe`,
  },
  {
    id: 'portable',
    name: 'seadive-portable.zip',
    label: 'Portable Bundle',
    desc: 'Both executables, example config, license, and documentation in one archive.',
    badge: 'No install',
    url: `${RELEASES_LATEST_URL}/download/seadive-portable.zip`,
  },
] as const;

export const PROVIDER_ITEMS = [
  { name: 'OpenAI', icon: 'openai' },
  { name: 'Google Gemini', icon: 'gemini' },
  { name: 'Anthropic', icon: 'anthropic' },
  { name: 'OpenRouter', icon: 'openrouter' },
  { name: 'Groq', icon: 'groq' },
  { name: 'DeepSeek', icon: 'deepseek' },
  { name: 'Mistral', icon: 'mistral' },
  { name: 'xAI', icon: 'xai' },
  { name: 'Together', icon: 'together' },
  { name: 'Ollama (Local)', icon: 'ollama' },
] as const;

export const PIPELINE_STAGES = [
  {
    step: '01',
    name: 'Observe',
    tag: 'PERCEPTION',
    latency: '11.96 ms P50 UIA',
    headline: 'Pruned trees and anchored diffs before sending a pixel.',
    body: 'Collects Windows UI Automation trees via IUIAutomationCacheRequest prefetch and loopback Chrome DevTools Protocol DOM with persistent element IDs. Unchanged screenshots are skipped — cutting 61.4%–64.9% of image turns — while look_at_region captures crisp ROI crops only when needed.',
    chips: ['UIA CacheRequest', 'DXGI + WGC', 'Windows OCR', 'OmniParser SoM', 'CDP DOM Diffs'],
    code: `> observe --window "Chrome" --diff-anchor=v4
  tree_nodes:    184 -> 37 pruned  (persistent element_id)
  screenshot:    SKIPPED (0 px delta from frame #11)
  event_hooks:   SetWinEventHook + CDP MutationObserver`,
  },
  {
    step: '02',
    name: 'Plan',
    tag: 'INTELLIGENCE',
    latency: '79.7% cache hit',
    headline: 'Turn-based, cached reasoning with any provider you pick.',
    body: 'Static-top prompt layouts unlock Anthropic cache_control and OpenAI prompt_cache_key. Deterministic FastPathIntent rules resolve obvious window, folder, and key commands with zero LLM calls — and local speech onset only pre-warms TLS & shell caches.',
    chips: ['10 Presets + Custom', 'Static Prefix Cache', 'FastPathIntent', 'Thinking Depth Control'],
    code: `> plan --provider custom --thinking auto
  fast_path:     miss (multi-step workflow)
  prefix_cache:  HIT 3,842 / 4,820 prompt tokens (79.7%)
  output:        typed JSON action lane[2] (untrusted)`,
  },
  {
    step: '03',
    name: 'Validate',
    tag: 'SAFETY GATE',
    latency: 'BLAKE3 bound',
    headline: 'Model output is untrusted input until locally verified.',
    body: 'Every action passes typed schema validation, canonical filesystem root containment, protected-path blocking, and loopback-only URL rules. In Confirm mode, approvals bind cryptographically to a BLAKE3 fingerprint so mutating a step invalidates prior consent.',
    chips: ['Typed Schema', 'BLAKE3 Fingerprint', 'Protected Paths', 'No Unrestricted Shell'],
    code: `> safety.check lane[0] -> fs.write("report.md")
  scope:         PASS (inside configured root)
  protected:     PASS (no OS / credential paths)
  approval:      CONFIRM required (hash: 9f4c...2a1b)`,
  },
  {
    step: '04',
    name: 'Act',
    tag: 'ACTUATION',
    latency: '0.41 ms P50',
    headline: 'Lane-parallel execution with native Win32 precision.',
    body: 'Independent lanes run concurrently while desktop-mutating barrier steps stay strictly ordered. SendInput executes validated clicks and keystrokes alongside an independent virtual cursor overlay excluded from screen capture via WDA_EXCLUDEFROMCAPTURE.',
    chips: ['SendInput Native', 'Lane-Parallel Waves', 'Virtual Cursor', 'WDA_EXCLUDEFROMCAPTURE'],
    code: `> actuate wave[1] (1 barrier + 1 parallel lane)
  lane.a:        SendInput click element_id=#14 (0.41 ms)
  lane.b:        cdp.wait_network_idle()      (127.0 ms)
  abort_guard:   Esc×2 / F5 / Ctrl+Alt+S armed`,
  },
  {
    step: '05',
    name: 'Verify',
    tag: 'POST-CONDITION',
    latency: '0% idle CPU',
    headline: 'Deterministic assertions check reality, then tear down.',
    body: 'Lightweight pre-action baselines feed assert_dom_change, assert_screen_change, and assert_focus_changed via task-scoped event hooks. On completion, hooks unregister immediately — returning Seadive to 0.00% idle CPU and logging redacted history to local SQLite.',
    chips: ['assert_dom_change', 'assert_screen_change', 'assert_focus_changed', 'SQLite WAL History'],
    code: `> verify post_conditions
  assert_focus_changed:  PASS (hwnd 0x2E0090)
  assert_dom_change:     PASS (+2 rows verified)
  teardown:              hooks removed, idle CPU = 0.00%`,
  },
] as const;

export const INTERFACE_SHOTS = {
  gui: [
    {
      id: 'gui-console',
      title: 'Command Center',
      caption: 'Structured command anchor + vertical execution timeline in Warm Alabaster light theme. Zero chatbot bubbles.',
      src: 'assets/gui-console.webp',
      tag: 'Core',
    },
    {
      id: 'gui-onboarding-1',
      title: 'Onboarding 1/3 · Safety',
      caption: 'Review local-first DPAPI storage, choose System / Light / Dark theme, and pick default approval mode.',
      src: 'assets/gui-onboarding-1-welcome.webp',
      tag: 'Setup',
    },
    {
      id: 'gui-onboarding-2',
      title: 'Onboarding 2/3 · Provider',
      caption: '10 built-in presets, local Ollama, or custom OpenAI-compatible URLs with one-click Fetch /models.',
      src: 'assets/gui-onboarding-2-provider.webp',
      tag: 'Setup',
    },
    {
      id: 'gui-onboarding-3',
      title: 'Onboarding 3/3 · Local Models',
      caption: 'Inspect built-in Windows OCR and optionally fetch Moonshine Medium STT & Icon Detection ONNX.',
      src: 'assets/gui-onboarding-3-ready.webp',
      tag: 'Setup',
    },
    {
      id: 'gui-providers',
      title: 'Providers',
      caption: 'Multi-key DPAPI credential store (keys.dpapi), thinking depth modes, and custom endpoints.',
      src: 'assets/gui-providers.webp',
      tag: 'Config',
    },
    {
      id: 'gui-workflows',
      title: 'Workflows',
      caption: 'Precondition-checked workflow replay stored locally in SQLite with secret write-time rejection.',
      src: 'assets/gui-workflows.webp',
      tag: 'Replay',
    },
    {
      id: 'gui-history',
      title: 'Activity',
      caption: 'Searchable local SQLite task timeline with secret redaction and zero screenshots persisted by default.',
      src: 'assets/gui-history.webp',
      tag: 'Audit',
    },
    {
      id: 'gui-settings',
      title: 'Settings',
      caption: 'Theme, motion preference, approval policy, vision/SoM toggles, local voice, and SHA-256 self-updater.',
      src: 'assets/gui-settings.webp',
      tag: 'System',
    },
  ],
  tui: [
    {
      id: 'tui-dashboard',
      title: 'Interactive Dashboard',
      caption: 'Ratatui terminal interface sharing the exact same in-process seadive-session core as the desktop GUI.',
      src: 'assets/tui-dashboard.webp',
      tag: 'Core',
    },
    {
      id: 'tui-setup-1',
      title: 'Setup 1/3 · Safety Mode',
      caption: 'Keyboard-driven first-run selection of Confirm, Auto-UI, Guide, or Full-Auto safety policy.',
      src: 'assets/tui-setup-1.webp',
      tag: 'Setup',
    },
    {
      id: 'tui-setup-2',
      title: 'Setup 2/3 · Provider',
      caption: 'Navigate 10 presets, Ollama, or custom OpenAI-compatible endpoints without leaving your terminal.',
      src: 'assets/tui-setup-2.webp',
      tag: 'Setup',
    },
    {
      id: 'tui-setup-3',
      title: 'Setup 3/3 · Keys & Models',
      caption: 'Store keys directly in keys.dpapi, pick a model ID, and download optional Moonshine or Icon ONNX.',
      src: 'assets/tui-setup-3.webp',
      tag: 'Setup',
    },
    {
      id: 'tui-providers',
      title: 'Providers Modal (F9)',
      caption: 'Switch active models, add custom URLs, and inspect credential status with Ctrl+P / F9.',
      src: 'assets/tui-providers.webp',
      tag: 'Config',
    },
    {
      id: 'tui-settings',
      title: 'Settings Modal (F3)',
      caption: 'Adjust approval mode, thinking depth, vision/SoM, voice runtime, and self-updates live.',
      src: 'assets/tui-settings.webp',
      tag: 'System',
    },
  ],
} as const;

export const BENCH_SUITES = [
  {
    suite: 'Full Suite (n=60)',
    key: 'full',
    clean: {
      ds: { pass: 73.3, count: '44/60', sbi: 71.86, ttfa: 3.08, turns: 6.23, retries: 0, cache: 79.4, cost: 0.2511, costPerPass: 0.0057 },
      gm: { pass: 68.3, count: '41/60', sbi: 66.79, ttfa: 4.04, turns: 3.55, retries: 8, cache: 1.0, cost: 0.8386, costPerPass: 0.0205 },
    },
    stt: {
      ds: { pass: 46.7, count: '28/60', sbi: 46.74, ttfa: 2.11, turns: 6.43, retries: 0, cache: 79.7, cost: 0.2604, costPerPass: 0.0093 },
      gm: { pass: 33.3, count: '20/60', sbi: 33.39, ttfa: 3.95, turns: 4.5, retries: 11, cache: 0.5, cost: 1.0952, costPerPass: 0.0548 },
    },
  },
  {
    suite: 'Smoke Suite (n=12)',
    key: 'smoke',
    clean: {
      ds: { pass: 100.0, count: '12/12', sbi: 94.36, ttfa: 2.75, turns: 5.42, retries: 0, cache: 81.1, cost: 0.0338, costPerPass: 0.0028 },
      gm: { pass: 83.3, count: '10/12', sbi: 78.51, ttfa: 5.13, turns: 3.08, retries: 2, cache: 0.0, cost: 0.1393, costPerPass: 0.0139 },
    },
    stt: {
      ds: { pass: 66.7, count: '8/12', sbi: 63.93, ttfa: 1.62, turns: 4.42, retries: 0, cache: 81.9, cost: 0.027, costPerPass: 0.0034 },
      gm: { pass: 41.7, count: '5/12', sbi: 37.66, ttfa: 6.38, turns: 4.5, retries: 6, cache: 0.0, cost: 0.1908, costPerPass: 0.0382 },
    },
  },
] as const;

export const NATIVE_LATENCIES = [
  { metric: 'Idle RAM (Working Set)', measured: '8.28 MiB', target: '≤ 65 MB', ratio: 12.7, note: '1.57 MiB private' },
  { metric: 'Active RAM (no local model)', measured: '51.52 MiB', target: '≤ 200 MB', ratio: 25.8, note: '33.36 MiB private' },
  { metric: 'Warm Startup (doctor --json)', measured: '89.75 ms', target: '< 500 ms', ratio: 18.0, note: 'P50 release build' },
  { metric: 'Local Action Dispatch', measured: '0.41 ms', target: '≤ 10 ms', ratio: 6.8, note: 'P95 0.68 ms (2.07× faster post-M6)' },
  { metric: 'UIA Shallow Tree Prefetch', measured: '11.96 ms', target: '≤ 50 ms', ratio: 23.9, note: 'IUIAutomationCacheRequest' },
  { metric: 'DXGI / WGC Primary Capture', measured: '117.65 ms', target: 'on-demand', ratio: 44.0, note: '2.27× faster P50 with reuse' },
  { metric: 'Silero VAD (32 ms frame)', measured: '138 µs', target: 'real-time', ratio: 4.3, note: '1-thread CPU ONNX' },
  { metric: 'Moonshine Streaming Finish', measured: '513 ms', target: 'post-speech', ratio: 32.0, note: '0.094 RTF on 7.6 s speech' },
] as const;

export const VOICE_COMPARISON = [
  { model: 'Moonshine Medium Streaming (en)', params: '245M', disk: '~192 MB dl', wer: '6.65%', arch: 'True streaming 50 Hz, zero 30 s padding', highlight: true },
  { model: 'Whisper Small', params: '244M', disk: '~480 MB FP16', wer: '~8.59%', arch: 'Fixed 30 s padded chunks', highlight: false },
  { model: 'Whisper Large-v3 Turbo', params: '809M', disk: '~1.6 GB FP16', wer: '~7.0–7.8%', arch: 'Fixed 30 s padded chunks', highlight: false },
  { model: 'Whisper Large-v3', params: '1.5B', disk: '~3.0 GB FP16', wer: '~7.44%', arch: 'Fixed 30 s padded chunks', highlight: false },
  { model: 'NVIDIA Parakeet TDT 0.6B', params: '~600M', disk: '~1.2 GB FP16', wer: '~4.5–6.5%', arch: 'FastConformer TDT (larger footprint)', highlight: false },
] as const;

export const APPROVAL_MODES = [
  {
    id: 'confirm',
    name: 'Confirm',
    flag: '--mode confirm',
    badge: 'Default',
    tone: 'success',
    summary: 'Prompts before any modifying or consequential action.',
    details: [
      'Reads and window observations proceed quietly.',
      'Shows always-on-top Yes / No overlay excluded from capture.',
      'Approvals bind to a BLAKE3 fingerprint of the exact action.',
      'Persisted in %APPDATA%\\Seadive\\config.toml across restarts.',
    ],
    matrix: { read: 'Allow', ui: 'Ask', fs: 'Ask', proc: 'Ask' },
  },
  {
    id: 'auto-ui',
    name: 'Auto-UI',
    flag: '--mode auto-ui',
    badge: 'Balanced',
    tone: 'warning',
    summary: 'Auto-approves desktop/browser clicks; still prompts for files and processes.',
    details: [
      'Speeds up multi-step UI navigation & form filling.',
      'Keeps explicit human gate on filesystem writes and process launches.',
      'Protected Windows, program, and credential paths remain blocked.',
      'Double-tap Esc (Esc×2) or press F5 anytime to halt instantly.',
    ],
    matrix: { read: 'Allow', ui: 'Allow', fs: 'Ask', proc: 'Ask' },
  },
  {
    id: 'guide',
    name: 'Guide',
    flag: '--mode guide',
    badge: 'Zero Input',
    tone: 'info',
    summary: 'Draws click-through visual overlays only — never injects mouse or keyboard input.',
    details: [
      'Ideal for learning unfamiliar apps or auditing a plan visually.',
      'Zero SendInput actuation leaves full physical control with you.',
      'Overlays render with WDA_EXCLUDEFROMCAPTURE and click-through flags.',
      'Dismiss anytime with F8 or Ctrl+Alt+X.',
    ],
    matrix: { read: 'Allow', ui: 'Overlay only', fs: 'Blocked', proc: 'Blocked' },
  },
  {
    id: 'full-auto',
    name: 'Full-Auto',
    flag: '--mode full-auto',
    badge: 'Supervised',
    tone: 'error',
    summary: 'Skips confirmation prompts while keeping validation, path scoping, and audit logs.',
    details: [
      'Use only when you fully trust the objective and active scope.',
      'Typed schema checks and canonical root containment stay active.',
      'Never elevates privileges or bypasses protected-path blocks.',
      'Every step records in local SQLite with secret redaction.',
    ],
    matrix: { read: 'Allow', ui: 'Allow', fs: 'Scoped', proc: 'Bounded' },
  },
] as const;

export const SAFETY_PILLARS = [
  {
    id: 'consent',
    title: 'Confirmed by default',
    body: 'Modifying actions pause for approval and bind cryptographically to a BLAKE3 fingerprint.',
  },
  {
    id: 'local',
    title: 'Local-first privacy',
    body: 'Keys live encrypted in keys.dpapi, voice audio never leaves your PC, and zero analytics ship.',
  },
  {
    id: 'boundaries',
    title: 'Hardened boundaries',
    body: 'Canonical root scoping, argv-only processes, and loopback CDP with password blanking.',
  },
  {
    id: 'verified',
    title: 'Clean visual & UI craft',
    body: 'Overlays stay hidden from capture (WDA_EXCLUDEFROMCAPTURE) with WCAG 2.2 AA contrast.',
  },
] as const;

export const GLOBAL_HOTKEYS = [
  { keys: ['Esc', '×2'], action: 'Abort running task immediately' },
  { keys: ['Ctrl', 'Alt', 'Y'], action: 'Approve pending overlay (Yes)' },
  { keys: ['Ctrl', 'Alt', 'N'], action: 'Deny pending overlay (No)' },
  { keys: ['Ctrl', 'Alt', 'X'], action: 'Dismiss annotation overlay' },
  { keys: ['Ctrl', 'Alt', 'M'], action: 'Mute Hands-Free notch' },
  { keys: ['Ctrl', 'Alt', 'S'], action: 'Stop task / Hands-Free mode' },
] as const;

export const ARCH_LAYERS = [
  {
    index: '01',
    name: 'Interfaces',
    summary: 'Native GUI (wgpu + glow) and Ratatui CLI/TUI sharing the same process.',
    crates: ['seadive-gui', 'seadive-cli'],
  },
  {
    index: '02',
    name: 'Orchestration & Safety',
    summary: 'In-process session loop, BLAKE3 approvals, provider adapters, and deterministic evals.',
    crates: ['seadive-session', 'seadive-agent', 'seadive-runtime', 'seadive-safety', 'seadive-intelligence', 'seadive-bench'],
  },
  {
    index: '03',
    name: 'Native Windows Layer',
    summary: 'UIA, DXGI/WGC capture, SendInput, loopback CDP, OCR, audio, and local SQLite.',
    crates: ['seadive-perception', 'seadive-windows', 'seadive-capture', 'seadive-actuation', 'seadive-browser', 'seadive-memory'],
  },
  {
    index: '04',
    name: 'Foundation',
    summary: 'Typed action schemas, validation rules, config, and structured tracing.',
    crates: ['seadive-core', 'seadive-telemetry'],
  },
] as const;

export const QUICKSTART_TABS = [
  {
    id: 'verify',
    label: '1 · Check & Doctor',
    code: `.\\seadive.exe --version
.\\seadive.exe doctor`,
  },
  {
    id: 'provider',
    label: '2 · Connect Local or Cloud',
    code: `# Local LM Studio / Ollama example
.\\seadive.exe provider add "LM Studio" \`
  --base-url http://localhost:1234/v1 --no-auth --use
.\\seadive.exe provider models "LM Studio"

# Or list built-in cloud presets
.\\seadive.exe provider list`,
  },
  {
    id: 'dryrun',
    label: '3 · Preview Plan (--dry-run)',
    code: `# Inspect a structured plan without executing any actions
.\\seadive.exe ask "Open Notepad and tell me its window title" --dry-run

# Run with default Confirm safety prompts
.\\seadive.exe ask "Open Notepad" --mode confirm`,
  },
  {
    id: 'launch',
    label: '4 · Launch GUI or TUI',
    code: `# Native Windows desktop app
.\\seadive-gui.exe

# Keyboard-driven terminal dashboard
.\\seadive.exe ui --setup`,
  },
] as const;
