use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;

use crate::schema::{BenchmarkRunReport, Domain, TaskTrace, Tier};

/// Writes `report.json`, `report.md`, standalone `report.html`, and `traces/<task_id>.jsonl`.
pub fn write_run_outputs(report: &BenchmarkRunReport, out_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(out_dir)?;
    let traces_dir = out_dir.join("traces");
    std::fs::create_dir_all(&traces_dir)?;

    let json = serde_json::to_string_pretty(report)?;
    std::fs::write(out_dir.join("report.json"), json)?;

    let md = render_markdown_report(report);
    std::fs::write(out_dir.join("report.md"), md)?;

    let html = render_html_report(report);
    std::fs::write(out_dir.join("report.html"), html)?;

    for task in &report.tasks {
        let trace_path = traces_dir.join(format!(
            "{}-{}-r{}.jsonl",
            task.task_id,
            task.prompt_variant.as_str(),
            task.repeat_index
        ));
        let mut lines = String::new();
        let meta = serde_json::json!({
            "type": "task_summary",
            "task_id": task.task_id,
            "variant": task.prompt_variant,
            "strict_pass": task.eval.strict_pass,
            "fast_path_triggered": task.fast_path_triggered,
            "fast_path_kind": task.fast_path_kind,
            "total_wall_ms": task.total_wall_ms,
            "score": task.score,
            "eval": task.eval,
        });
        lines.push_str(&serde_json::to_string(&meta)?);
        lines.push('\n');
        for turn in &task.turns {
            let line = serde_json::json!({ "type": "turn", "turn": turn });
            lines.push_str(&serde_json::to_string(&line)?);
            lines.push('\n');
        }
        std::fs::write(trace_path, lines)?;
    }

    Ok(())
}

/// Regenerates `report.md` and `report.html` from an existing `report.json`.
pub fn regenerate_reports(report_json: &Path, out_dir: &Path) -> Result<()> {
    let raw = std::fs::read_to_string(report_json)?;
    let report: BenchmarkRunReport = serde_json::from_str(&raw)?;
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(out_dir.join("report.md"), render_markdown_report(&report))?;
    std::fs::write(out_dir.join("report.html"), render_html_report(&report))?;
    Ok(())
}

/// Renders the comprehensive Markdown report.
#[must_use]
pub fn render_markdown_report(report: &BenchmarkRunReport) -> String {
    let sc = &report.scorecard;
    let m = &report.metadata;
    let mut s = String::with_capacity(8192);

    let _ = writeln!(s, "# seadive-bench Report — `{}`\n", m.run_id);
    if m.dry_run {
        let _ = writeln!(
            s,
            "> **DRY RUN:** LLM calls were skipped; evaluators ran against untouched seeded sandboxes to validate zero false positives and report generation.\n"
        );
    }
    let _ = writeln!(
        s,
        "- **Timestamp:** `{}` | **Git SHA:** `{}` | **Suite:** `{}` | **Prompt Mode:** `{}`",
        m.timestamp_utc, m.git_sha, m.suite, m.prompt_mode
    );
    let _ = writeln!(
        s,
        "- **Provider:** `{}` | **Model:** `{}` | **Thinking:** `{}` | **Repeats:** `{}`\n",
        m.provider, m.model, m.thinking_mode, m.repeats
    );

    let _ = writeln!(s, "## Executive Scorecard\n");
    let _ = writeln!(s, "| Metric | Value |");
    let _ = writeln!(s, "| :--- | ---: |");
    let _ = writeln!(
        s,
        "| **Strict Pass@1** | **{:.1}%** ({}/{}) |",
        sc.strict_pass_rate_pct, sc.passed_tasks, sc.total_tasks
    );
    let _ = writeln!(s, "| **Composite SBI** | **{:.2}** / 100 |", sc.sbi);
    if let Some(stt) = sc.stt_pass_rate_pct {
        let _ = writeln!(s, "| STT Realistic Pass@1 | {:.1}% |", stt);
    }
    if let Some(clean) = sc.clean_pass_rate_pct {
        let _ = writeln!(s, "| Clean Pass@1 | {:.1}% |", clean);
    }
    if let Some(ret) = sc.stt_robustness_retention_pct {
        let _ = writeln!(s, "| STT Robustness Retention | {:.1}% |", ret);
    }
    let _ = writeln!(s, "| Mean Accuracy (`A`) | {:.2} |", sc.mean_accuracy);
    let _ = writeln!(
        s,
        "| Mean Speed (`S`, accuracy-gated) | {:.2} |",
        sc.mean_speed
    );
    let _ = writeln!(
        s,
        "| Mean Efficiency (`E`, accuracy-gated) | {:.2} |",
        sc.mean_efficiency
    );
    let _ = writeln!(
        s,
        "| Engine Speed Index | {:.2} / 100 |",
        sc.engine_speed_index
    );
    let _ = writeln!(
        s,
        "| Median / P95 Wall Time | {} ms / {} ms |",
        sc.median_wall_ms, sc.p95_wall_ms
    );
    let _ = writeln!(
        s,
        "| Median TTFA | {} |",
        sc.median_ttfa_ms
            .map_or_else(|| "n/a".to_string(), |v| format!("{v} ms"))
    );
    let _ = writeln!(
        s,
        "| P50 / P95 Local Overhead | {} ms / {} ms |",
        sc.p50_local_overhead_ms, sc.p95_local_overhead_ms
    );
    let _ = writeln!(
        s,
        "| Total API Calls / Actions (Avg/Call) | {} / {} ({:.2}) |",
        sc.total_api_calls, sc.total_actions_executed, sc.avg_actions_per_api_call
    );
    let _ = writeln!(s, "| Prompt Cache Hit % | {:.1}% |", sc.cache_hit_pct);
    let _ = writeln!(s, "| Zero-Pixel Turn % | {:.1}% |", sc.zero_pixel_turn_pct);
    let _ = writeln!(s, "| Total Run Cost (USD) | \\${:.4} |", sc.total_cost_usd);
    let _ = writeln!(
        s,
        "| Fast-Path Audit (`fast_path_triggered`) | {} / {} tasks |\n",
        sc.fast_path_count, sc.total_tasks
    );

    // Domain x Tier Matrix
    let _ = writeln!(s, "## Domain × Tier Pass Matrix\n");
    let _ = writeln!(s, "| Domain | T1 | T2 | T3 | T4 | Total |");
    let _ = writeln!(s, "| :--- | ---: | ---: | ---: | ---: | ---: |");
    for d in Domain::all() {
        let mut cells = Vec::new();
        for tier in Tier::all() {
            let bucket: Vec<&TaskTrace> = report
                .tasks
                .iter()
                .filter(|t| t.domain == d && t.tier == tier)
                .collect();
            if bucket.is_empty() {
                cells.push("—".to_string());
            } else {
                let ok = bucket.iter().filter(|t| t.eval.strict_pass).count();
                cells.push(format!("{ok}/{}", bucket.len()));
            }
        }
        let all_d: Vec<&TaskTrace> = report.tasks.iter().filter(|t| t.domain == d).collect();
        let tot_cell = if all_d.is_empty() {
            "—".to_string()
        } else {
            let ok = all_d.iter().filter(|t| t.eval.strict_pass).count();
            format!(
                "{ok}/{} ({:.0}%)",
                all_d.len(),
                ok as f64 / all_d.len() as f64 * 100.0
            )
        };
        let _ = writeln!(
            s,
            "| {} | {} | {} | {} | {} | {} |",
            d.display_name(),
            cells[0],
            cells[1],
            cells[2],
            cells[3],
            tot_cell
        );
    }

    // Per-Task Summary Table
    let _ = writeln!(s, "\n## Per-Task Results\n");
    let _ = writeln!(
        s,
        "| Task | Domain | Tier | Variant | Status | Milestones | Wall ms | TTFA ms | Local ms | LLM ms | Turns | API | Tokens | Cost | FastPath | Failure |"
    );
    let _ = writeln!(
        s,
        "| :--- | :--- | :---: | :--- | :---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :---: | :--- |"
    );
    for t in &report.tasks {
        let pass_lbl = if t.eval.strict_pass { "PASS" } else { "FAIL" };
        let ms_passed = t.eval.milestones.iter().filter(|x| x.passed).count();
        let ttfa = t
            .time_to_first_action_ms
            .map_or_else(|| "—".to_string(), |v| v.to_string());
        let fail = t.eval.failure_category.map_or("—", |c| c.as_str());
        let _ = writeln!(
            s,
            "| `{}` | {} | T{} | {} | {} | {}/{} ({:.0}%) | {} | {} | {} | {} | {} | {} | {} | \\${:.4} | {} | {} |",
            t.task_id,
            t.domain.as_str(),
            t.tier.as_u8(),
            t.prompt_variant.as_str(),
            pass_lbl,
            ms_passed,
            t.eval.milestones.len(),
            t.eval.milestone_score,
            t.total_wall_ms,
            ttfa,
            t.total_local_runtime_ms,
            t.total_llm_api_ms,
            t.total_turns,
            t.total_api_calls,
            t.total_prompt_tokens + t.total_completion_tokens,
            t.total_cost_usd,
            if t.fast_path_triggered { "YES" } else { "no" },
            fail
        );
    }

    // Top 10 Slowest Turns
    let mut flat_turns: Vec<(&str, usize, u64, u64, u64)> = Vec::new();
    for t in &report.tasks {
        for tr in &t.turns {
            let llm_ms: u64 = tr.api_calls.iter().map(|c| c.api_total_ms).sum();
            flat_turns.push((
                &t.task_id,
                tr.turn_index,
                tr.turn_wall_ms,
                tr.observe.total_observe_ms,
                llm_ms,
            ));
        }
    }
    flat_turns.sort_by_key(|a| std::cmp::Reverse(a.2));
    if !flat_turns.is_empty() {
        let _ = writeln!(s, "\n## Top 10 Slowest Turns\n");
        let _ = writeln!(s, "| Task | Turn | Total ms | Observe ms | LLM ms |");
        let _ = writeln!(s, "| :--- | ---: | ---: | ---: | ---: |");
        for (id, idx, tot, obs, llm) in flat_turns.into_iter().take(10) {
            let _ = writeln!(s, "| `{id}` | {idx} | {tot} | {obs} | {llm} |");
        }
    }

    // Failure Taxonomy Breakdown
    let _ = writeln!(s, "\n## Failure Taxonomy\n");
    if sc.failure_breakdown.is_empty() {
        let _ = writeln!(s, "No failures recorded.");
    } else {
        let _ = writeln!(s, "| Category | Count |");
        let _ = writeln!(s, "| :--- | ---: |");
        for (cat, cnt) in &sc.failure_breakdown {
            let _ = writeln!(s, "| `{cat}` | {cnt} |");
        }
    }

    s
}

/// Renders a single-file, zero-CDN interactive Swiss HTML dashboard with Turn Waterfall charts.
#[must_use]
pub fn render_html_report(report: &BenchmarkRunReport) -> String {
    let sc = &report.scorecard;
    let m = &report.metadata;
    let data_json = serde_json::to_string(report)
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</script>", "<\\/script>");

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>seadive-bench · {run_id}</title>
<style>
:root{{--bg:#0d1016;--surface:#151a24;--border:#252c3b;--text:#edf1f7;--muted:#8f9bb3;--accent:#4c8dff;--ok:#34c77b;--bad:#f06565;--obs:#38bdf8;--enc:#a78bfa;--ttft:#f59e0b;--stream:#ef4444;--act:#22c55e;--ver:#14b8a6}}
@media(prefers-color-scheme:light){{:root{{--bg:#f6f7f9;--surface:#ffffff;--border:#e2e6ee;--text:#111827;--muted:#64748b}}}}
*{{box-sizing:border-box}}body{{margin:0;background:var(--bg);color:var(--text);font:13px/1.45 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;padding:24px}}
.wrap{{max-width:1280px;margin:0 auto}}
header{{display:flex;justify-content:space-between;align-items:baseline;border-bottom:1px solid var(--border);padding-bottom:14px;margin-bottom:20px;gap:12px;flex-wrap:wrap}}
h1{{margin:0;font-size:20px;letter-spacing:-0.02em}}.meta{{color:var(--muted);font-size:12px}}
.kpis{{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:12px;margin-bottom:20px}}
.card{{background:var(--surface);border:1px solid var(--border);border-radius:10px;padding:14px}}
.kpi-label{{color:var(--muted);font-size:11px;text-transform:uppercase;letter-spacing:.05em}}.kpi-val{{font-size:22px;font-weight:700;margin-top:4px}}
.grid2{{display:grid;grid-template-columns:1fr 1fr;gap:16px;margin-bottom:20px}}@media(max-width:860px){{.grid2{{grid-template-columns:1fr}}}}
.bar-row{{display:flex;align-items:center;gap:10px;margin:8px 0}}.bar-lbl{{width:130px;font-size:12px}}.bar-track{{flex:1;height:10px;background:var(--border);border-radius:5px;overflow:hidden}}.bar-fill{{height:100%;background:var(--accent)}}
.legend{{display:flex;gap:14px;flex-wrap:wrap;font-size:11px;color:var(--muted);margin:8px 0 12px}}.dot{{display:inline-block;width:9px;height:9px;border-radius:2px;margin-right:4px}}
details.task{{background:var(--surface);border:1px solid var(--border);border-radius:8px;margin-bottom:8px;overflow:hidden}}
details.task summary{{padding:10px 14px;cursor:pointer;display:grid;grid-template-columns:70px 1fr 90px 80px 90px 80px 80px;gap:8px;align-items:center;list-style:none}}
details.task summary:hover{{background:rgba(76,141,255,.06)}}
.badge{{display:inline-block;padding:2px 7px;border-radius:999px;font-size:11px;font-weight:600;text-align:center}}
.pass{{background:rgba(52,199,123,.15);color:var(--ok)}}.fail{{background:rgba(240,101,101,.15);color:var(--bad)}}
.detail-body{{border-top:1px solid var(--border);padding:14px;background:rgba(0,0,0,.08)}}
.wf-row{{display:flex;align-items:center;gap:10px;margin:5px 0}}.wf-lbl{{width:64px;color:var(--muted);font-size:11px}}.wf-track{{flex:1;height:18px;background:rgba(128,128,128,.12);border-radius:4px;display:flex;overflow:hidden}}
.seg{{height:100%}}
pre{{background:var(--bg);border:1px solid var(--border);border-radius:6px;padding:10px;overflow:auto;font-size:11px;max-height:220px}}
</style>
</head>
<body>
<div class="wrap">
<header>
  <div><h1>seadive-bench · {run_id}</h1><div class="meta">{model} ({provider}) · {git_sha} · suite={suite} · prompt={prompt_mode} · {dry_note}</div></div>
  <div class="meta">{ts}</div>
</header>
<section class="kpis">
  <div class="card"><div class="kpi-label">Strict Pass@1</div><div class="kpi-val">{pass_rate:.1}%</div><div class="meta">{passed}/{total} tasks</div></div>
  <div class="card"><div class="kpi-label">Composite SBI</div><div class="kpi-val">{sbi:.2}</div><div class="meta">A={acc:.1} · S={spd:.1} · E={eff:.1}</div></div>
  <div class="card"><div class="kpi-label">Median Wall</div><div class="kpi-val">{med_wall} ms</div><div class="meta">P95: {p95_wall} ms</div></div>
  <div class="card"><div class="kpi-label">Local Overhead</div><div class="kpi-val">{p50_loc} ms</div><div class="meta">Engine idx: {eng:.1}</div></div>
  <div class="card"><div class="kpi-label">Cache Hit / 0-px</div><div class="kpi-val">{cache:.0}% / {zpx:.0}%</div><div class="meta">{api_calls} API calls</div></div>
  <div class="card"><div class="kpi-label">Total Cost</div><div class="kpi-val">${cost:.4}</div><div class="meta">Fast-path: {fp}</div></div>
</section>
<section class="grid2">
  <div class="card"><strong>Domain Pass Rates</strong><div id="domains"></div></div>
  <div class="card"><strong>Failure Taxonomy</strong><div id="failures"></div></div>
</section>
<section class="card">
  <strong>Task Traces &amp; Turn Waterfall Timelines</strong>
  <div class="legend">
    <span><i class="dot" style="background:var(--obs)"></i>Observe</span>
    <span><i class="dot" style="background:var(--enc)"></i>Encode</span>
    <span><i class="dot" style="background:var(--ttft)"></i>LLM TTFT</span>
    <span><i class="dot" style="background:var(--stream)"></i>LLM Stream</span>
    <span><i class="dot" style="background:var(--act)"></i>Actuate</span>
    <span><i class="dot" style="background:var(--ver)"></i>Verify</span>
  </div>
  <div id="tasks"></div>
</section>
</div>
<script id="bench-data" type="application/json">{data_json}</script>
<script>
const R = JSON.parse(document.getElementById('bench-data').textContent);
const domEl = document.getElementById('domains');
Object.entries(R.scorecard.domain_pass_rates || {{}}).forEach(([k,v]) => {{
  domEl.innerHTML += `<div class="bar-row"><div class="bar-lbl">${{k}}</div><div class="bar-track"><div class="bar-fill" style="width:${{v.toFixed(1)}}%"></div></div><div style="width:44px;text-align:right">${{v.toFixed(0)}}%</div></div>`;
}});
const failEl = document.getElementById('failures');
const fKeys = Object.entries(R.scorecard.failure_breakdown || {{}});
if (!fKeys.length) failEl.innerHTML = '<div class="meta" style="margin-top:8px">No failures recorded.</div>';
fKeys.forEach(([k,v]) => {{ failEl.innerHTML += `<div class="bar-row"><div class="bar-lbl" style="width:190px">${{k}}</div><div class="bar-track"><div class="bar-fill" style="background:var(--bad);width:${{(v/R.scorecard.total_tasks*100).toFixed(1)}}%"></div></div><div style="width:32px;text-align:right">${{v}}</div></div>`; }});
const tasksEl = document.getElementById('tasks');
R.tasks.forEach(t => {{
  const cls = t.eval.strict_pass ? 'pass' : 'fail';
  const lbl = t.eval.strict_pass ? 'PASS' : 'FAIL';
  const maxTurn = Math.max(1, ...t.turns.map(tr => tr.turn_wall_ms || 1));
  const wf = t.turns.map(tr => {{
    const obs = Math.max(0, (tr.observe?.total_observe_ms || 0) - (tr.observe?.image_encode_ms || 0));
    const enc = tr.observe?.image_encode_ms || 0;
    const ttft = tr.api_calls.reduce((a,c) => a + (c.ttft_ms || 0), 0);
    const stream = tr.api_calls.reduce((a,c) => a + Math.max(0, (c.api_total_ms||0) - (c.ttft_ms||0)), 0);
    const act = tr.actions.reduce((a,x) => a + (x.actuation_ms || 0), 0);
    const ver = tr.actions.reduce((a,x) => a + (x.verify_ms || 0), 0);
    const sum = Math.max(maxTurn, obs+enc+ttft+stream+act+ver, 1);
    const pct = v => (v / sum * 100).toFixed(2) + '%';
    return `<div class="wf-row"><div class="wf-lbl">T${{tr.turn_index}} (${{tr.turn_wall_ms}}ms)</div><div class="wf-track" title="obs=${{obs}}ms enc=${{enc}}ms ttft=${{ttft}}ms stream=${{stream}}ms act=${{act}}ms ver=${{ver}}ms">
      <div class="seg" style="background:var(--obs);width:${{pct(obs)}}"></div>
      <div class="seg" style="background:var(--enc);width:${{pct(enc)}}"></div>
      <div class="seg" style="background:var(--ttft);width:${{pct(ttft)}}"></div>
      <div class="seg" style="background:var(--stream);width:${{pct(stream)}}"></div>
      <div class="seg" style="background:var(--act);width:${{pct(act)}}"></div>
      <div class="seg" style="background:var(--ver);width:${{pct(ver)}}"></div>
    </div></div>`;
  }}).join('') || '<div class="meta">No turns recorded.</div>';
  const ms = t.eval.milestones.map(x => `${{x.passed?'✓':'✗'}} ${{x.id}}: ${{x.evidence}}`).join('\\n');
  const d = document.createElement('details');
  d.className = 'task';
  d.innerHTML = `<summary>
    <span class="badge ${{cls}}">${{lbl}}</span>
    <span><strong>${{t.task_id}}</strong> — ${{t.title}} <small class="meta">(${{t.domain}}/T${{t.tier}}/${{t.prompt_variant}})</small></span>
    <span>SBI ${{t.score.sbi_score.toFixed(1)}}</span>
    <span>${{t.total_wall_ms}} ms</span>
    <span>local ${{t.total_local_runtime_ms}} ms</span>
    <span>${{t.total_api_calls}} API</span>
    <span>$${{t.total_cost_usd.toFixed(4)}}</span>
  </summary><div class="detail-body">
    <div class="meta" style="margin-bottom:8px"><strong>Prompt:</strong> ${{t.prompt_text}}</div>
    ${{wf}}
    <pre>${{ms}}</pre>
    <details><summary class="meta" style="padding:4px 0;display:block">Inspect raw turn JSON</summary><pre>${{JSON.stringify(t.turns, null, 2)}}</pre></details>
  </div>`;
  tasksEl.appendChild(d);
}});
</script>
</body></html>"#,
        run_id = html_escape(&m.run_id),
        model = html_escape(&m.model),
        provider = html_escape(&m.provider),
        git_sha = html_escape(&m.git_sha),
        suite = html_escape(&m.suite),
        prompt_mode = html_escape(&m.prompt_mode),
        dry_note = if m.dry_run { "DRY RUN" } else { "LIVE RUN" },
        ts = html_escape(&m.timestamp_utc),
        pass_rate = sc.strict_pass_rate_pct,
        passed = sc.passed_tasks,
        total = sc.total_tasks,
        sbi = sc.sbi,
        acc = sc.mean_accuracy,
        spd = sc.mean_speed,
        eff = sc.mean_efficiency,
        med_wall = sc.median_wall_ms,
        p95_wall = sc.p95_wall_ms,
        p50_loc = sc.p50_local_overhead_ms,
        eng = sc.engine_speed_index,
        cache = sc.cache_hit_pct,
        zpx = sc.zero_pixel_turn_pct,
        api_calls = sc.total_api_calls,
        cost = sc.total_cost_usd,
        fp = sc.fast_path_count,
        data_json = data_json,
    )
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Side-by-side comparison delta summary between two benchmark reports.
#[derive(Debug, Clone)]
pub struct CompareSummary {
    pub pass_rate_delta_pct: f64,
    pub sbi_delta: f64,
    pub median_wall_delta_ms: i64,
    pub p95_wall_delta_ms: i64,
    pub local_p50_delta_ms: i64,
    pub cost_delta_usd: f64,
    pub cache_hit_delta_pct: f64,
    pub newly_passed: Vec<String>,
    pub regressed: Vec<String>,
    pub markdown: String,
}

/// Compares `run_a` (baseline) against `run_b` (candidate) and builds a delta Markdown table.
#[must_use]
pub fn compare_reports(run_a: &BenchmarkRunReport, run_b: &BenchmarkRunReport) -> CompareSummary {
    let a = &run_a.scorecard;
    let b = &run_b.scorecard;

    let pass_rate_delta_pct = b.strict_pass_rate_pct - a.strict_pass_rate_pct;
    let sbi_delta = b.sbi - a.sbi;
    let median_wall_delta_ms = b.median_wall_ms as i64 - a.median_wall_ms as i64;
    let p95_wall_delta_ms = b.p95_wall_ms as i64 - a.p95_wall_ms as i64;
    let local_p50_delta_ms = b.p50_local_overhead_ms as i64 - a.p50_local_overhead_ms as i64;
    let cost_delta_usd = b.total_cost_usd - a.total_cost_usd;
    let cache_hit_delta_pct = b.cache_hit_pct - a.cache_hit_pct;

    let map_a: BTreeMap<(String, String), bool> = run_a
        .tasks
        .iter()
        .map(|t| {
            (
                (t.task_id.clone(), t.prompt_variant.as_str().to_string()),
                t.eval.strict_pass,
            )
        })
        .collect();
    let map_b: BTreeMap<(String, String), bool> = run_b
        .tasks
        .iter()
        .map(|t| {
            (
                (t.task_id.clone(), t.prompt_variant.as_str().to_string()),
                t.eval.strict_pass,
            )
        })
        .collect();

    let mut newly_passed = Vec::new();
    let mut regressed = Vec::new();
    for (key, pb) in &map_b {
        if let Some(pa) = map_a.get(key) {
            if !pa && *pb {
                newly_passed.push(format!("{} ({})", key.0, key.1));
            } else if *pa && !pb {
                regressed.push(format!("{} ({})", key.0, key.1));
            }
        }
    }

    let mut md = String::new();
    let _ = writeln!(
        md,
        "# seadive-bench Comparison: `{}` vs `{}`\n",
        run_a.metadata.run_id, run_b.metadata.run_id
    );
    let _ = writeln!(md, "| Metric | Run A | Run B | Delta |");
    let _ = writeln!(md, "| :--- | ---: | ---: | ---: |");
    let _ = writeln!(
        md,
        "| Strict Pass@1 | {:.1}% | {:.1}% | {:+.1}% |",
        a.strict_pass_rate_pct, b.strict_pass_rate_pct, pass_rate_delta_pct
    );
    let _ = writeln!(
        md,
        "| Composite SBI | {:.2} | {:.2} | {:+.2} |",
        a.sbi, b.sbi, sbi_delta
    );
    let _ = writeln!(
        md,
        "| Median Wall ms | {} | {} | {:+} |",
        a.median_wall_ms, b.median_wall_ms, median_wall_delta_ms
    );
    let _ = writeln!(
        md,
        "| P95 Wall ms | {} | {} | {:+} |",
        a.p95_wall_ms, b.p95_wall_ms, p95_wall_delta_ms
    );
    let _ = writeln!(
        md,
        "| P50 Local Overhead ms | {} | {} | {:+} |",
        a.p50_local_overhead_ms, b.p50_local_overhead_ms, local_p50_delta_ms
    );
    let _ = writeln!(
        md,
        "| Cache Hit % | {:.1}% | {:.1}% | {:+.1}% |",
        a.cache_hit_pct, b.cache_hit_pct, cache_hit_delta_pct
    );
    let _ = writeln!(
        md,
        "| Total Cost (USD) | \\${:.4} | \\${:.4} | {:+.4} |",
        a.total_cost_usd, b.total_cost_usd, cost_delta_usd
    );
    let _ = writeln!(
        md,
        "\n## Newly Passed ({})\n{}\n",
        newly_passed.len(),
        if newly_passed.is_empty() {
            "- none".to_string()
        } else {
            newly_passed
                .iter()
                .map(|s| format!("- `{s}`"))
                .collect::<Vec<_>>()
                .join("\n")
        }
    );
    let _ = writeln!(
        md,
        "## Regressed ({})\n{}",
        regressed.len(),
        if regressed.is_empty() {
            "- none".to_string()
        } else {
            regressed
                .iter()
                .map(|s| format!("- `{s}`"))
                .collect::<Vec<_>>()
                .join("\n")
        }
    );

    CompareSummary {
        pass_rate_delta_pct,
        sbi_delta,
        median_wall_delta_ms,
        p95_wall_delta_ms,
        local_p50_delta_ms,
        cost_delta_usd,
        cache_hit_delta_pct,
        newly_passed,
        regressed,
        markdown: md,
    }
}
