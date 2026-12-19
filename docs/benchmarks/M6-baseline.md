# Seadive M6 Baseline Performance Report

Measured on **Windows 11 x64** (`target/release/seadive.exe` built with `rustc 1.100.1` MSVC `14.44.35207`, `opt-level = 3`, `lto = "thin"`, `codegen-units = 1`).

## Reproduction Command

```powershell
.\scripts\benchmark.ps1 -Iterations 25
```

This builds the optimized release binary, runs 1 warmup invocation followed by 10 timed `seadive.exe doctor --json` warm startups, and executes `seadive.exe benchmark --iterations 25 --capture` inside a single live process measuring Win32 memory (`GetProcessMemoryInfo`), CPU time (`GetProcessTimes`), window enumeration, UI Automation shallow tree traversal, local action dispatch (`Orchestrator` + `FilesystemScope`), and on-demand Windows Graphics Capture readback.

## Summary vs `SPEC.md` §14.1 Targets

| Metric | `SPEC.md` Target | Measured (Release) | Status |
|---|---|---|---|
| Idle RAM | `<= 65 MB` | `8.28 MiB` Working Set (`1.57 MiB` Private) | PASS |
| Active RAM (without local model) | `<= 200 MB` | `51.52 MiB` Working Set (`33.36 MiB` Private) | PASS |
| Idle CPU | `< 1%` average | `0.00%` over 250 ms dwell | PASS |
| Local action dispatch | `P95 <= 10 ms` | `P50 = 0.32 ms`, `P95 = 1.41 ms`, `P99 = 1.79 ms` (`n=25`) | PASS |
| Simple UIA observation | `P95 <= 50 ms` | `P50 = 16.66 ms`, `P95 = 22.70 ms`, `P99 = 60.85 ms` (`n=25`) | PASS |
| Warm startup | `< 500 ms` | `P50 = 89.75 ms`, `P95 = 102.89 ms`, `max = 102.89 ms` (`n=10`) | PASS |

## Full Distribution Breakdown

| Benchmark | Samples | Min (ms) | P50 (ms) | P95 (ms) | P99 (ms) | Max (ms) | Mean (ms) |
|---|---|---|---|---|---|---|---|
| `warm_startup` (`doctor --json`) | 10 | 84.03 | 89.75 | 102.89 | 102.89 | 102.89 | - |
| `window_enumeration` | 25 | 0.17 | 0.21 | 0.32 | 1.05 | 1.05 | 0.25 |
| `local_dispatch` (`FsList` via `Orchestrator`) | 25 | 0.25 | 0.32 | 1.41 | 1.79 | 1.79 | 0.54 |
| `uia_shallow_tree` (depth 1, max 16) | 25 | 12.06 | 16.66 | 22.70 | 60.85 | 60.85 | 18.45 |
| `wgc_capture_primary` | 5 | 246.91 | 267.37 | 329.45 | 329.45 | 329.45 | 272.96 |

## Analysis & Optimization Notes (`M6.6`)

- All six `SPEC.md` §14.1 resource and latency budgets pass with substantial headroom in the release profile (`8.28 MiB` idle vs `65 MB` limit, `51.52 MiB` active vs `200 MB` limit, `1.41 ms` P95 dispatch vs `10 ms`, `22.70 ms` P95 UIA vs `50 ms`, `102.89 ms` P95 warm startup vs `500 ms`).
- **Idle CPU (`0.00%`)**: No background screen polling or capture timer runs when idle; UIA runs on a dedicated COM MTA worker (`UiaClient`) only on request.
- **WGC Capture (`267.37 ms` P50)**: Primary display capture creates a DXGI/D3D11 staging readback session on the dedicated `seadive-wgc` worker only when visual fallback (`--capture` or `--vision`) is explicitly requested, keeping steady-state GPU/CPU load near zero.
- **Cloud Provider Latency**: External OpenAI API round-trip latency depends on network conditions and model responsiveness and was not benchmarked live without an API key (`M3.13`).

## Local On-Device Voice STT (`moonshine-medium-streaming-en`, CPU-Only ONNX)

Measured on **Windows 11 x64** (`Intel(R) Core(TM) Ultra 7 255H`, 16 logical CPUs, `23.4 GiB` RAM, no GPU execution provider — strictly `ort::ep::CPU`) via `target/release/seadive.exe voice transcribe <wav> --json` using the default 4-thread CPU budget:

| Metric | Short Command (`2,595 ms` speech) | Longer Command (`8,710 ms` speech) | Notes |
|---|---|---|---|
| Cold model load (once per session) | `2,293 ms` (`2.25 s` CPU time) | `2,235 ms` (`2.19 s` CPU time) | Cached in RAM for subsequent `[F2]` commands (`0 ms` reload) |
| CPU inference latency (warm) | `570 ms` (`4.55x` faster than real-time) | `2,476 ms` (`3.52x` faster than real-time) | Strictly CPU ONNX (`4` intra-op threads, `1` inter-op thread) |
| Active CPU utilization during inference | `1.48 s` CPU time (~`2.60` cores / `~16.3%` total) | `6.88 s` CPU time (~`2.78` cores / `~17.4%` total) | Returns to `0.00%` idle CPU between commands |
| Baseline Working Set (before model load) | `10.21 MiB` (`2.65 MiB` Private) | `10.40 MiB` (`2.92 MiB` Private) | Process does not allocate model weights until `[F2]`/`[F3]`/`voice` runs |
| After load Working Set (`Private`) | `348.59 MiB` (`334.79 MiB`) | `346.74 MiB` (`333.14 MiB`) | `~336–338 MiB` Working Set delta (`~330–332 MiB` Private delta) |
| After inference Working Set (`Private`) | `340.05 MiB` (`326.13 MiB`) | `349.05 MiB` (`334.30 MiB`) | Total footprint stays `< 360 MiB` Working Set |
| Thread sweep comparison (`2` / `4` / `6` threads) | `760 ms` / `585 ms` / `580 ms` | `3,501 ms` / `2,484 ms` / `2,315 ms` | Default capped at `4` threads (`6` threads adds `~28%` CPU burn for `<7%` gain) |
| Model footprint on disk | `289.3 MiB` unpacked (`192.4 MiB` `.tar.gz`) | `289.3 MiB` unpacked (`192.4 MiB` `.tar.gz`) | `frontend.ort`, `encoder.ort`, `adapter.ort`, `cross_kv.ort`, `decoder_kv.ort`, `tokenizer.bin`, `streaming_config.json` |

## Post-M6 Performance Optimization Pass (Hybrid P-Core + Streaming + HTTP/2 SSE)

Measured on the same **Windows 11 x64** system (`Intel(R) Core(TM) Ultra 7 255H`, `GetSystemCpuSetInformation` hybrid topology `[0, 1, 10, 11, 12, 13]` 6 P-cores) using `target/release/seadive.exe`:

| Benchmark | Pre-Optimization / M6 | Post-Optimization | Notes |
|---|---|---|---|
| `window_enumeration` (`n=25`) | `P50 = 0.21 ms` | `P50 = 0.25 ms` | Cache-friendly snapshot |
| `local_dispatch` (`n=25`) | `P95 = 1.41 ms` | `P95 = 0.68 ms` (`P50 = 0.41 ms`) | `2.07x` faster P95 |
| `uia_shallow_tree` (`n=25`) | `P50 = 16.66 ms` (`P95 = 22.70 ms`) | `P50 = 11.96 ms` (`P95 = 15.13 ms`) | `IUIAutomationCacheRequest` prefetch + P-core affinity (`28%–33%` faster) |
| `wgc_capture_primary` (`n=5`) | `P50 = 267.37 ms` (`P95 = 329.45 ms`) | `P50 = 117.65 ms` (`P95 = 282.80 ms`) | `2.27x` faster P50; DXGI staging texture & COM factory reuse |
| `warm_startup` (`n=10`) | `P50 = 89.75 ms` | `P50 = 97.20 ms` (`P95 = 114.00 ms`) | `< 500 ms` budget |
| `voice transcribe` cold CLI (`7,635 ms` speech) | `2,171 ms` infer (`4` threads, `6.16 s` CPU) | `716 ms` infer (`6` P-cores, `4.23 s` CPU) | `3.03x` faster (`0.094` RTF), shared P-core ORT pool + spin control + Level3 |
| Moonshine `SINGLE_SHOT_FRONTEND` (warm, `7,635 ms` speech) | - | `605 ms` total (`65.6 ms` frontend) | `64,000`-sample frontend batching (`3.59x` faster than `2,171 ms`) |
| Moonshine `STREAM_POST_SPEECH` (live streaming finish) | - | `513 ms` post-speech finish | Real-time incremental encoding during speech (`4.23x` faster), identical transcript |
| `silero_vad` CPU ONNX (`32 ms` frame) | `load = 187 ms`, `avg = 151 us` | `load = 141 ms`, `avg = 138 us` | Independent 1-thread pool + zero-alloc ring buffer + zero-sqrt silence gate |
