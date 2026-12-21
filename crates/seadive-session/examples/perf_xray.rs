use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use seadive_capture::capture_primary_monitor_shared;
use seadive_core::{CliOverrides, ScreenPoint, default_config_path, load_config_from_env};
use seadive_intelligence::{
    EncodedFrameImage, IconDetectSession, IntelligenceError, IntelligenceProvider, OpenAiProvider,
    SomTextRegion, StructuredSchemaKind, analyze_prompt, build_compact_context_with_analysis,
    compute_som_grounding_on_frame, downscale_frame_for_vlm, encode_frame_png_bytes,
    format_compact_prompt_context, ground_prompt, paint_som_marks_scaled_in_place,
    paint_vision_telemetry_grid_scaled_in_place, recommended_cpu_threads,
    resolve_icon_detect_model_path,
};
use seadive_perception::observe_desktop;
use seadive_runtime::CancelToken;
use seadive_session::{collect_provider_env_keys, resolve_keys_for_provider_at, resolve_keys_path};
use seadive_windows::{
    UiaClient, active_window, encode_frame_jpeg_bytes, enumerate_windows,
    recognize_frame_text_shared,
};
use serde_json::{Value, json};

struct StaticCreds(String);

impl seadive_intelligence::CredentialSource for StaticCreds {
    fn resolve_api_key(&self, _target: &str) -> std::result::Result<String, IntelligenceError> {
        Ok(self.0.clone())
    }
}

fn print_turn_usage(label: &str, ok: bool, summary: &str, u: seadive_intelligence::TurnUsage) {
    // Gemini 3.5 Flash-Lite: $0.30/1M input ($0.03 cached), $2.50/1M output+thinking
    let uncached = u.prompt_tokens.saturating_sub(u.cached_tokens);
    let cost_usd = (uncached as f64 * 0.30
        + u.cached_tokens as f64 * 0.03
        + (u.completion_tokens + u.reasoning_tokens) as f64 * 2.50)
        / 1_000_000.0;
    println!(
        "{:<34} | ok={:<5} | ttft={:6}ms | tot={:6}ms | req={:7.1}KB img={:6.1}KB | in={:5} (cache={:5}) | out={:4} think={:4} | ${:.5} | {}",
        label,
        ok,
        u.ttft_ms,
        u.total_ms,
        u.wire_bytes as f64 / 1024.0,
        u.image_bytes as f64 / 1024.0,
        u.prompt_tokens,
        u.cached_tokens,
        u.completion_tokens,
        u.reasoning_tokens,
        cost_usd,
        summary
    );
}

fn b64_encode(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn pct(samples: &mut [f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len() - 1) as f64 * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

#[derive(Default, Debug)]
struct ApiStats {
    label: String,
    status: u16,
    ttft_ms: f64,
    total_ms: f64,
    req_bytes: usize,
    resp_bytes: usize,
    prompt_tokens: u64,
    cached_tokens: u64,
    completion_tokens: u64,
    reasoning_tokens: u64,
    ok: bool,
    note: String,
}

async fn run_openai_sse_probe(
    client: &reqwest::Client,
    url: &str,
    api_key: &str,
    label: &str,
    body: Value,
) -> ApiStats {
    let mut stats = ApiStats {
        label: label.to_string(),
        ..Default::default()
    };
    let bytes = match serde_json::to_vec(&body) {
        Ok(b) => b,
        Err(e) => {
            stats.note = format!("serialize err: {e}");
            return stats;
        }
    };
    stats.req_bytes = bytes.len();
    let start = Instant::now();
    let resp = match client
        .post(url)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream, application/json")
        .bearer_auth(api_key)
        .body(bytes)
        .timeout(Duration::from_secs(45))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            stats.total_ms = start.elapsed().as_secs_f64() * 1000.0;
            stats.note = format!("send err: {e}");
            return stats;
        }
    };
    stats.status = resp.status().as_u16();
    let mut first_content = false;
    let mut acc_text = String::new();
    let mut raw = Vec::new();
    let is_sse = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));
    let mut resp = resp;
    while let Ok(Some(chunk)) = resp.chunk().await {
        raw.extend_from_slice(&chunk);
        if is_sse && !first_content {
            let s = String::from_utf8_lossy(&raw);
            for line in s.lines() {
                if let Some(d) = line.trim().strip_prefix("data:") {
                    let d = d.trim();
                    if d.is_empty() || d == "[DONE]" {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(d) {
                        if let Some(piece) = v
                            .pointer("/choices/0/delta/content")
                            .and_then(Value::as_str)
                            && !piece.is_empty()
                        {
                            stats.ttft_ms = start.elapsed().as_secs_f64() * 1000.0;
                            first_content = true;
                            break;
                        }
                    }
                }
            }
        }
    }
    stats.total_ms = start.elapsed().as_secs_f64() * 1000.0;
    stats.resp_bytes = raw.len();
    let body_str = String::from_utf8_lossy(&raw);
    if !is_sse {
        stats.ttft_ms = stats.total_ms;
        if let Ok(v) = serde_json::from_str::<Value>(&body_str) {
            if let Some(u) = v.get("usage") {
                stats.prompt_tokens = u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
                stats.completion_tokens = u
                    .get("completion_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                stats.cached_tokens = u
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                stats.reasoning_tokens = u
                    .pointer("/completion_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
            }
            if stats.status == 200 {
                acc_text = v
                    .pointer("/choices/0/message/content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                stats.ok = !acc_text.is_empty();
            } else {
                stats.note = body_str.chars().take(180).collect();
            }
        } else {
            stats.note = body_str.chars().take(180).collect();
        }
        return stats;
    }

    for line in body_str.lines() {
        if let Some(d) = line.trim().strip_prefix("data:") {
            let d = d.trim();
            if d.is_empty() || d == "[DONE]" {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(d) {
                if let Some(piece) = v
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str)
                {
                    acc_text.push_str(piece);
                }
                if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
                    stats.prompt_tokens =
                        u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(0);
                    stats.completion_tokens = u
                        .get("completion_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    stats.cached_tokens = u
                        .pointer("/prompt_tokens_details/cached_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    stats.reasoning_tokens = u
                        .pointer("/completion_tokens_details/reasoning_tokens")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                }
            }
        }
    }
    stats.ok = stats.status == 200 && !acc_text.is_empty();
    if stats.status != 200 {
        stats.note = body_str.chars().take(180).collect();
    } else {
        stats.note = format!("out_chars={}", acc_text.len());
    }
    stats
}

async fn run_native_gemini_probe(
    client: &reqwest::Client,
    model: &str,
    api_key: &str,
    label: &str,
    body: Value,
) -> ApiStats {
    let url =
        format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent");
    let bytes = serde_json::to_vec(&body).unwrap_or_default();
    let mut stats = ApiStats {
        label: label.to_string(),
        req_bytes: bytes.len(),
        ..Default::default()
    };
    let start = Instant::now();
    let resp = match client
        .post(&url)
        .header("content-type", "application/json")
        .header("x-goog-api-key", api_key)
        .body(bytes)
        .timeout(Duration::from_secs(45))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            stats.total_ms = start.elapsed().as_secs_f64() * 1000.0;
            stats.note = format!("send err: {e}");
            return stats;
        }
    };
    stats.status = resp.status().as_u16();
    let raw = resp.bytes().await.unwrap_or_default();
    stats.total_ms = start.elapsed().as_secs_f64() * 1000.0;
    stats.ttft_ms = stats.total_ms;
    stats.resp_bytes = raw.len();
    let s = String::from_utf8_lossy(&raw);
    if let Ok(v) = serde_json::from_str::<Value>(&s) {
        if let Some(u) = v.get("usageMetadata") {
            stats.prompt_tokens = u
                .get("promptTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            stats.completion_tokens = u
                .get("candidatesTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            stats.cached_tokens = u
                .get("cachedContentTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            stats.reasoning_tokens = u
                .get("thoughtsTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
        }
        if stats.status == 200 {
            let txt = v
                .pointer("/candidates/0/content/parts/0/text")
                .and_then(Value::as_str)
                .unwrap_or("");
            stats.ok = !txt.is_empty();
            stats.note = format!("out_chars={}", txt.len());
        } else {
            stats.note = s.chars().take(180).collect();
        }
    }
    stats
}

fn print_api_stats(s: &ApiStats) {
    // Gemini 3.5 Flash-Lite: $0.30/1M input ($0.03 cached), $2.50/1M output+thinking
    let uncached = s.prompt_tokens.saturating_sub(s.cached_tokens);
    let cost_usd = (uncached as f64 * 0.30
        + s.cached_tokens as f64 * 0.03
        + (s.completion_tokens + s.reasoning_tokens) as f64 * 2.50)
        / 1_000_000.0;
    println!(
        "{:<34} | http={} | ttft={:6.0}ms | tot={:6.0}ms | req={:7.1}KB | in={:5} (cache={:5}) | out={:4} think={:4} | ${:.5} | {}",
        s.label,
        s.status,
        s.ttft_ms,
        s.total_ms,
        s.req_bytes as f64 / 1024.0,
        s.prompt_tokens,
        s.cached_tokens,
        s.completion_tokens,
        s.reasoning_tokens,
        cost_usd,
        s.note
    );
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let run_api = args.iter().any(|a| a == "--api");
    let run_after = args.iter().any(|a| a == "--after");
    let jpeg_path = args
        .windows(2)
        .find(|w| w[0] == "--jpeg")
        .map(|w| std::path::PathBuf::from(&w[1]));
    let save_png = args
        .windows(2)
        .find(|w| w[0] == "--save-png")
        .map(|w| std::path::PathBuf::from(&w[1]));

    let cfg_path = default_config_path();
    let loaded = load_config_from_env(cfg_path.as_deref(), false, &CliOverrides::default())
        .context("failed loading config")?;
    let cfg = loaded.config;
    println!("=== CONFIG ===");
    println!(
        "model={} base_url={} timeout_ms={} max_retries={} vision={} thinking={:?}",
        cfg.intelligence.model,
        cfg.intelligence.base_url,
        cfg.intelligence.timeout_ms,
        cfg.intelligence.max_retries,
        cfg.intelligence.vision_enabled,
        cfg.intelligence.thinking_mode
    );

    println!("\n=== LOCAL PERCEPTION BENCHMARK (live desktop) ===");
    let uia = UiaClient::connect().context("UIA connect failed")?;
    let mut win_ms = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        let _ = enumerate_windows()?;
        win_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "enumerate_windows      p50={:6.2}ms p95={:6.2}ms",
        pct(&mut win_ms, 0.5),
        pct(&mut win_ms, 0.95)
    );

    let fg = active_window().ok();
    if let Some(ref w) = fg {
        println!(
            "active_window: {} ({}) {}x{}",
            w.title,
            w.process_name.as_deref().unwrap_or("?"),
            w.rect.width(),
            w.rect.height()
        );
    }
    for (depth, max_n) in [(14usize, 140usize), (8, 100), (6, 72), (4, 48)] {
        let mut ms = Vec::new();
        let mut last_len = 0;
        for _ in 0..5 {
            let t = Instant::now();
            if let Ok(obs) = observe_desktop(&uia, None, depth, max_n, None) {
                last_len = obs.tree.len();
            }
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!(
            "observe_desktop d={depth:2} m={max_n:3} p50={:6.2}ms p95={:6.2}ms nodes={last_len}",
            pct(&mut ms, 0.5),
            pct(&mut ms, 0.95)
        );
    }

    let t0 = Instant::now();
    let frame_cold = capture_primary_monitor_shared(Duration::from_secs(3))
        .context("DXGI cold capture failed")?;
    println!(
        "capture_primary COLD   {:6.2}ms ({}x{}, {:.1}MB BGRA)",
        t0.elapsed().as_secs_f64() * 1000.0,
        frame_cold.width,
        frame_cold.height,
        frame_cold.bgra_pixels.len() as f64 / (1024.0 * 1024.0)
    );
    let mut cap_ms = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let _ = capture_primary_monitor_shared(Duration::from_secs(3))?;
        cap_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "capture_primary WARM   p50={:6.2}ms p95={:6.2}ms",
        pct(&mut cap_ms, 0.5),
        pct(&mut cap_ms, 0.95)
    );

    if let Some(ref p) = save_png {
        let raw_png = encode_frame_png_bytes(&frame_cold)?;
        std::fs::write(p, &raw_png)?;
        println!(
            "saved raw capture PNG ({:.1}KB) to {}",
            raw_png.len() as f64 / 1024.0,
            p.display()
        );
    }

    let t = Instant::now();
    let (scaled_1568, sx1568, sy1568) = downscale_frame_for_vlm(&frame_cold, 1568);
    println!(
        "downscale_1568         {:6.2}ms ({}x{})",
        t.elapsed().as_secs_f64() * 1000.0,
        scaled_1568.width,
        scaled_1568.height
    );
    let t = Instant::now();
    let (scaled_1280, _, _) = downscale_frame_for_vlm(&frame_cold, 1280);
    println!(
        "downscale_1280         {:6.2}ms ({}x{})",
        t.elapsed().as_secs_f64() * 1000.0,
        scaled_1280.width,
        scaled_1280.height
    );
    let t = Instant::now();
    let (_scaled_480, _, _) = downscale_frame_for_vlm(&frame_cold, 480);
    println!(
        "downscale_480          {:6.2}ms",
        t.elapsed().as_secs_f64() * 1000.0
    );

    // Windows OCR cold + warm
    let origin = ScreenPoint { x: 0, y: 0 };
    let t = Instant::now();
    let ocr_lines = recognize_frame_text_shared(&frame_cold, origin).unwrap_or_default();
    println!(
        "windows_ocr FULL COLD  {:6.2}ms (lines={})",
        t.elapsed().as_secs_f64() * 1000.0,
        ocr_lines.len()
    );
    let mut ocr_ms = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        let _ = recognize_frame_text_shared(&frame_cold, origin);
        ocr_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "windows_ocr FULL WARM  p50={:6.2}ms p95={:6.2}ms",
        pct(&mut ocr_ms, 0.5),
        pct(&mut ocr_ms, 0.95)
    );
    let s1280_arc = Arc::new(scaled_1280.clone());
    let t = Instant::now();
    let ocr_1280 = recognize_frame_text_shared(&s1280_arc, origin).unwrap_or_default();
    println!(
        "windows_ocr 1280 WARM  {:6.2}ms (lines={})",
        t.elapsed().as_secs_f64() * 1000.0,
        ocr_1280.len()
    );

    // icon_detect ONNX
    let model_path = resolve_icon_detect_model_path(None);
    let mut icons = Vec::new();
    if model_path.is_file() {
        let t = Instant::now();
        let mut sess = IconDetectSession::load(&model_path, recommended_cpu_threads())?;
        println!(
            "icon_detect LOAD       {:6.2}ms (threads={})",
            t.elapsed().as_secs_f64() * 1000.0,
            recommended_cpu_threads()
        );
        let t = Instant::now();
        icons = sess.detect(&frame_cold, origin).unwrap_or_default();
        println!(
            "icon_detect INFER #1   {:6.2}ms (icons={})",
            t.elapsed().as_secs_f64() * 1000.0,
            icons.len()
        );
        let mut onnx_ms = Vec::new();
        for _ in 0..3 {
            let t = Instant::now();
            let _ = sess.detect(&frame_cold, origin);
            onnx_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        println!(
            "icon_detect INFER WARM p50={:6.2}ms p95={:6.2}ms",
            pct(&mut onnx_ms, 0.5),
            pct(&mut onnx_ms, 0.95)
        );
    } else {
        println!("icon_detect model not found at {}", model_path.display());
    }

    // Build realistic CompactContext
    let obs = observe_desktop(&uia, None, 14, 140, None)?;
    let instruction = "Click the Search button and type hello world";
    let analysis = analyze_prompt(instruction);
    let mut ctx = build_compact_context_with_analysis(instruction, &analysis, &obs, &[], 72, None);
    let ocr_som: Vec<SomTextRegion> = ocr_lines
        .iter()
        .map(|l| SomTextRegion {
            text: l.text.clone(),
            rect: l.rect,
        })
        .collect();
    let t = Instant::now();
    let som_n =
        compute_som_grounding_on_frame(&mut ctx, &frame_cold, origin, &ocr_som, &icons, &[]);
    println!(
        "som_grounding_compute  {:6.2}ms (marks={} sections={})",
        t.elapsed().as_secs_f64() * 1000.0,
        som_n,
        ctx.sections.len()
    );
    let pre = ground_prompt(
        &analysis,
        &ctx.windows,
        &ctx.elements,
        &ctx.som_marks,
        None,
        &[],
        &ctx.sections,
    );
    ctx = ctx.with_preprocess(pre);

    // Paint badges + grid + encode PNG
    let mut painted = scaled_1568.clone();
    let t = Instant::now();
    paint_som_marks_scaled_in_place(&mut painted, origin, &ctx.som_marks, sx1568, sy1568);
    paint_vision_telemetry_grid_scaled_in_place(
        &mut painted,
        origin,
        Some(ScreenPoint { x: 500, y: 500 }),
        None,
        sx1568,
        sy1568,
    );
    println!(
        "paint_som+grid_1568    {:6.2}ms",
        t.elapsed().as_secs_f64() * 1000.0
    );

    let t = Instant::now();
    let png_painted = encode_frame_png_bytes(&painted)?;
    println!(
        "encode_png 1568+SoM+gd {:6.2}ms ({:.1}KB, b64={:.1}KB)",
        t.elapsed().as_secs_f64() * 1000.0,
        png_painted.len() as f64 / 1024.0,
        (png_painted.len() * 4 / 3) as f64 / 1024.0
    );
    let t = Instant::now();
    let png_raw_1568 = encode_frame_png_bytes(&scaled_1568)?;
    println!(
        "encode_png 1568 raw    {:6.2}ms ({:.1}KB, b64={:.1}KB)",
        t.elapsed().as_secs_f64() * 1000.0,
        png_raw_1568.len() as f64 / 1024.0,
        (png_raw_1568.len() * 4 / 3) as f64 / 1024.0
    );
    let t = Instant::now();
    let png_raw_1280 = encode_frame_png_bytes(&scaled_1280)?;
    println!(
        "encode_png 1280 raw    {:6.2}ms ({:.1}KB, b64={:.1}KB)",
        t.elapsed().as_secs_f64() * 1000.0,
        png_raw_1280.len() as f64 / 1024.0,
        (png_raw_1280.len() * 4 / 3) as f64 / 1024.0
    );

    let t = Instant::now();
    let jpg_1280_cold = encode_frame_jpeg_bytes(&scaled_1280, 0.80)?;
    println!(
        "encode_jpg 1280 q80 C  {:6.2}ms ({:.1}KB, b64={:.1}KB)",
        t.elapsed().as_secs_f64() * 1000.0,
        jpg_1280_cold.len() as f64 / 1024.0,
        (jpg_1280_cold.len() * 4 / 3) as f64 / 1024.0
    );
    let mut jpg_ms = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let _ = encode_frame_jpeg_bytes(&scaled_1280, 0.80)?;
        jpg_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    println!(
        "encode_jpg 1280 q80 W  p50={:6.2}ms p95={:6.2}ms",
        pct(&mut jpg_ms, 0.5),
        pct(&mut jpg_ms, 0.95)
    );
    let t = Instant::now();
    let jpg_1568 = encode_frame_jpeg_bytes(&painted, 0.85)?;
    println!(
        "encode_jpg 1568+SoM q85{:6.2}ms ({:.1}KB, b64={:.1}KB)",
        t.elapsed().as_secs_f64() * 1000.0,
        jpg_1568.len() as f64 / 1024.0,
        (jpg_1568.len() * 4 / 3) as f64 / 1024.0
    );

    let schema_bytes = serde_json::to_vec(StructuredSchemaKind::TurnPlan.response_format_value())?;
    let ctx_json = serde_json::to_vec(&ctx)?;
    let mut ctx_no_pre = ctx.clone();
    ctx_no_pre.preprocess = None;
    let ctx_no_pre_bytes = serde_json::to_vec(&ctx_no_pre)?;
    let compact_prompt = format_compact_prompt_context("plan_turn", &ctx);
    println!("\n=== WIRE PAYLOAD SIZE AUDIT ===");
    println!(
        "TurnPlan strict json_schema : {:6.1} KB",
        schema_bytes.len() as f64 / 1024.0
    );
    println!(
        "CompactContext (full+pre)   : {:6.1} KB (elements={} som={} wins={})",
        ctx_json.len() as f64 / 1024.0,
        ctx.elements.len(),
        ctx.som_marks.len(),
        ctx.windows.len()
    );
    println!(
        "CompactContext (no pre)     : {:6.1} KB",
        ctx_no_pre_bytes.len() as f64 / 1024.0
    );
    println!(
        "Compact prompt text (NEW)   : {:6.1} KB ({} bytes, {:.1}x smaller than JSON)",
        compact_prompt.len() as f64 / 1024.0,
        compact_prompt.len(),
        ctx_json.len() as f64 / compact_prompt.len().max(1) as f64
    );
    println!(
        "PNG 1568+SoM+grid base64    : {:6.1} KB",
        (png_painted.len() * 4 / 3) as f64 / 1024.0
    );
    println!(
        "JPEG 1280 q80 base64 (NEW)  : {:6.1} KB ({:.1}x smaller than PNG 1568)",
        (jpg_1280_cold.len() * 4 / 3) as f64 / 1024.0,
        png_painted.len() as f64 / jpg_1280_cold.len().max(1) as f64
    );

    if !run_api {
        println!("\n(Pass --api to run live A/B provider latency & token audit.)");
        return Ok(());
    }

    let keys_path = resolve_keys_path(cfg_path.as_deref());
    let env_keys = collect_provider_env_keys(&|k| std::env::var(k).ok());
    let api_keys = resolve_keys_for_provider_at(
        keys_path.as_deref(),
        &env_keys,
        &cfg.intelligence.base_url,
        cfg.intelligence.preset.as_deref(),
        &cfg.intelligence.credential_target,
    );
    let Some(api_key) = api_keys.into_iter().next() else {
        println!("\nNo API key resolved; skipping live API probes.");
        return Ok(());
    };

    let jpeg_url = if let Some(ref jp) = jpeg_path
        && jp.is_file()
    {
        let jb = std::fs::read(jp)?;
        println!(
            "Loaded external JPEG ({:.1}KB) from {}",
            jb.len() as f64 / 1024.0,
            jp.display()
        );
        Some(format!("data:image/jpeg;base64,{}", b64_encode(&jb)))
    } else {
        None
    };

    if run_after {
        println!(
            "\n=== LIVE OpenAiProvider::plan_turn AFTER-FIX BENCHMARK ({}) ===",
            cfg.intelligence.model
        );
        let provider = OpenAiProvider::new(
            cfg.intelligence.clone(),
            Arc::new(StaticCreds(api_key.clone())),
        )?;
        provider.warm_connection().await;
        let cancel = CancelToken::new();

        // 1. Rich-UIA / text-only turn (no image)
        let mut ctx_text = ctx.clone();
        ctx_text.screenshot = None;
        ctx_text.encoded_image = None;
        match provider.plan_turn(&ctx_text, &cancel).await {
            Ok(plan) => {
                let u = provider.take_last_turn_usage().unwrap_or_default();
                print_turn_usage(
                    "AFTER_text_only_plan_turn",
                    true,
                    &format!(
                        "done={} steps={} needs_vis={}",
                        plan.done,
                        plan.steps.len(),
                        plan.needs_vision
                    ),
                    u,
                );
            }
            Err(err) => println!("AFTER_text_only_plan_turn          | ERR: {err}"),
        }

        // 2. Vision turn with native WinRT JPEG 1280 q=0.80 (cold)
        let mut ctx_jpg = ctx.clone();
        ctx_jpg.screenshot = Some(scaled_1280.clone());
        ctx_jpg.encoded_image = Some(EncodedFrameImage {
            mime_type: "image/jpeg",
            bytes: jpg_1280_cold.clone(),
        });
        match provider.plan_turn(&ctx_jpg, &cancel).await {
            Ok(plan) => {
                let u = provider.take_last_turn_usage().unwrap_or_default();
                print_turn_usage(
                    "AFTER_jpg_1280_q80_cold",
                    true,
                    &format!(
                        "done={} steps={} needs_vis={}",
                        plan.done,
                        plan.steps.len(),
                        plan.needs_vision
                    ),
                    u,
                );
            }
            Err(err) => println!("AFTER_jpg_1280_q80_cold            | ERR: {err}"),
        }

        // 3. Vision turn with native WinRT JPEG 1280 q=0.80 (repeat -> cache read)
        match provider.plan_turn(&ctx_jpg, &cancel).await {
            Ok(plan) => {
                let u = provider.take_last_turn_usage().unwrap_or_default();
                print_turn_usage(
                    "AFTER_jpg_1280_q80_repeat",
                    true,
                    &format!(
                        "done={} steps={} needs_vis={}",
                        plan.done,
                        plan.steps.len(),
                        plan.needs_vision
                    ),
                    u,
                );
            }
            Err(err) => println!("AFTER_jpg_1280_q80_repeat          | ERR: {err}"),
        }

        // 4. Draw/annotation vision turn with JPEG 1568+SoM q=0.85
        let mut ctx_draw = ctx.clone();
        ctx_draw.screenshot = Some(painted.clone());
        ctx_draw.encoded_image = Some(EncodedFrameImage {
            mime_type: "image/jpeg",
            bytes: jpg_1568.clone(),
        });
        match provider.plan_turn(&ctx_draw, &cancel).await {
            Ok(plan) => {
                let u = provider.take_last_turn_usage().unwrap_or_default();
                print_turn_usage(
                    "AFTER_jpg_1568_SoM_q85",
                    true,
                    &format!(
                        "done={} steps={} needs_vis={}",
                        plan.done,
                        plan.steps.len(),
                        plan.needs_vision
                    ),
                    u,
                );
            }
            Err(err) => println!("AFTER_jpg_1568_SoM_q85             | ERR: {err}"),
        }
        return Ok(());
    }

    let png_url = format!("data:image/png;base64,{}", b64_encode(&png_painted));
    let ctx_str = String::from_utf8_lossy(
        &json!({ "mode": "plan_turn", "context": ctx })
            .to_string()
            .into_bytes(),
    )
    .into_owned();
    let sys_prompt = "You are Seadive's fast Windows computer-use agent running in an observe -> act -> re-observe loop. Output ONLY valid JSON matching {\"done\": bool, \"summary\": string, \"display_text\": string|null, \"question\": string|null, \"needs_vision\": bool, \"blocked\": bool, \"steps\": [ActionStep, ...]} with NO extra fields. Prefer element_id targeting, batch independent steps, do not emit blind waits, and set display_text <= 14 words.";
    let schema = StructuredSchemaKind::TurnPlan.response_format_value();
    let json_obj = json!({ "type": "json_object" });
    let model = &cfg.intelligence.model;
    let url = format!(
        "{}/chat/completions",
        cfg.intelligence.base_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .pool_max_idle_per_host(4)
        .tcp_nodelay(true)
        .build()?;

    println!("\n=== LIVE API A/B MATRIX ({model}) ===");
    // Warm TLS/HTTP2 first
    let _ = client
        .get(format!(
            "{}/models",
            cfg.intelligence.base_url.trim_end_matches('/')
        ))
        .bearer_auth(&api_key)
        .send()
        .await;

    let mut slim_lines = String::new();
    slim_lines.push_str("Goal: Click the Search button and type hello world\n");
    if let Some(ref w) = ctx.active_window {
        slim_lines.push_str(&format!(
            "Active: {} \"{}\" [{}x{}]\n",
            w.id.0,
            w.title,
            w.rect.width(),
            w.rect.height()
        ));
    }
    for (i, el) in ctx.elements.iter().take(40).enumerate() {
        let id = i + 1;
        slim_lines.push_str(&format!(
            "#{id} {} \"{}\" [{},{}..{},{}]\n",
            el.control_type_name, el.name, el.rect.left, el.rect.top, el.rect.right, el.rect.bottom
        ));
    }
    println!(
        "Slim text ctx (40 els)      : {:6.1} KB ({} bytes)",
        slim_lines.len() as f64 / 1024.0,
        slim_lines.len()
    );

    let cases: Vec<(&str, Value)> = vec![
        (
            "I_tiny_text_floor",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": json_obj, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":"Reply JSON {\"ok\":true}."},{"role":"user","content":"ping"}]
            }),
        ),
        (
            "F0_slim_text_jsonobj_min",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": json_obj, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":slim_lines}]
            }),
        ),
        (
            "F_ctx_text_strict_minimal",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": schema, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":ctx_str}]
            }),
        ),
        (
            "G_ctx_text_jsonobj_minimal",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": json_obj, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":ctx_str}]
            }),
        ),
        (
            "H_ctx_text_jsonobj_none",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": json_obj, "reasoning_effort": "none",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":ctx_str}]
            }),
        ),
        (
            "A1_png_strict_high_minimal",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": schema, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":png_url,"detail":"high"}}]}]
            }),
        ),
        (
            "A2_png_strict_high_min_repeat",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": schema, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":png_url,"detail":"high"}}]}]
            }),
        ),
        (
            "B_png_strict_low_minimal",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": schema, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":png_url,"detail":"low"}}]}]
            }),
        ),
        (
            "C_png_strict_auto_minimal",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": schema, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":png_url,"detail":"auto"}}]}]
            }),
        ),
        (
            "K_png_strict_high_NO_reasoning",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": schema,
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":png_url,"detail":"high"}}]}]
            }),
        ),
        (
            "L_png_jsonobj_high_minimal",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": json_obj, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":png_url,"detail":"high"}}]}]
            }),
        ),
        (
            "M_slim_text_strict_minimal",
            json!({
                "model": model, "stream": true, "stream_options": {"include_usage": true},
                "response_format": schema, "reasoning_effort": "minimal",
                "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":slim_lines}]
            }),
        ),
    ];

    for (label, body) in cases {
        let s = run_openai_sse_probe(&client, &url, &api_key, label, body).await;
        print_api_stats(&s);
    }
    if let Some(jurl) = jpeg_url {
        let s = run_openai_sse_probe(&client, &url, &api_key, "D_jpeg_jsonobj_auto_minimal", json!({
            "model": model, "stream": true, "stream_options": {"include_usage": true},
            "response_format": json_obj, "reasoning_effort": "minimal",
            "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":jurl,"detail":"auto"}}]}]
        })).await;
        print_api_stats(&s);
        let s2 = run_openai_sse_probe(&client, &url, &api_key, "E_jpeg_strict_high_minimal", json!({
            "model": model, "stream": true, "stream_options": {"include_usage": true},
            "response_format": schema, "reasoning_effort": "minimal",
            "messages": [{"role":"system","content":sys_prompt},{"role":"user","content":[{"type":"text","text":ctx_str},{"type":"image_url","image_url":{"url":jurl,"detail":"high"}}]}]
        })).await;
        print_api_stats(&s2);
    }

    // Native Gemini generateContent comparison
    let n1 = run_native_gemini_probe(&client, model, &api_key, "N1_native_text_think_min", json!({
        "systemInstruction": {"parts": [{"text": sys_prompt}]},
        "contents": [{"role":"user","parts":[{"text": ctx_str}]}],
        "generationConfig": {"responseMimeType":"application/json","thinkingConfig":{"thinkingLevel":"MINIMAL"}}
    })).await;
    print_api_stats(&n1);

    let png_b64_raw = b64_encode(&png_painted);
    let n2 = run_native_gemini_probe(&client, model, &api_key, "N2_native_png_med_res", json!({
        "systemInstruction": {"parts": [{"text": sys_prompt}]},
        "contents": [{"role":"user","parts":[{"text": ctx_str},{"inlineData":{"mimeType":"image/png","data":png_b64_raw}}]}],
        "generationConfig": {"responseMimeType":"application/json","mediaResolution":"MEDIA_RESOLUTION_MEDIUM","thinkingConfig":{"thinkingLevel":"MINIMAL"}}
    })).await;
    print_api_stats(&n2);

    let n3 = run_native_gemini_probe(&client, model, &api_key, "N3_native_png_low_res", json!({
        "systemInstruction": {"parts": [{"text": sys_prompt}]},
        "contents": [{"role":"user","parts":[{"text": ctx_str},{"inlineData":{"mimeType":"image/png","data":png_b64_raw}}]}],
        "generationConfig": {"responseMimeType":"application/json","mediaResolution":"MEDIA_RESOLUTION_LOW","thinkingConfig":{"thinkingLevel":"MINIMAL"}}
    })).await;
    print_api_stats(&n3);

    Ok(())
}
