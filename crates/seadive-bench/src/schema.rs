use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Task workforce domain (6 domains × 10 tasks = 60 tasks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    Finance,
    Dev,
    Web,
    Windows,
    Admin,
    Visual,
}

impl Domain {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Finance => "finance",
            Self::Dev => "dev",
            Self::Web => "web",
            Self::Windows => "windows",
            Self::Admin => "admin",
            Self::Visual => "visual",
        }
    }

    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Finance => "Finance & Ops",
            Self::Dev => "Dev & DevOps",
            Self::Web => "Web Browser",
            Self::Windows => "Windows Native",
            Self::Admin => "Admin & Comms",
            Self::Visual => "Visual & Recovery",
        }
    }

    #[must_use]
    pub const fn all() -> [Self; 6] {
        [
            Self::Finance,
            Self::Dev,
            Self::Web,
            Self::Windows,
            Self::Admin,
            Self::Visual,
        ]
    }
}

/// Difficulty tier reflecting action horizon, cross-app complexity, and recovery traps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Tier {
    Quick = 1,
    Standard = 2,
    CrossAppPro = 3,
    LongHorizon = 4,
}

impl Tier {
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Quick => "T1 Quick",
            Self::Standard => "T2 Standard",
            Self::CrossAppPro => "T3 Cross-App Pro",
            Self::LongHorizon => "T4 Long-Horizon",
        }
    }

    #[must_use]
    pub const fn all() -> [Self; 4] {
        [
            Self::Quick,
            Self::Standard,
            Self::CrossAppPro,
            Self::LongHorizon,
        ]
    }
}

/// Prompt realism track. `SttRealistic` is the default scored track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptVariantKind {
    Clean,
    SttRealistic,
    Adversarial,
}

impl PromptVariantKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::SttRealistic => "stt_realistic",
            Self::Adversarial => "adversarial",
        }
    }
}

/// Dual prompt variants (plus optional adversarial variant) per task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptVariants {
    pub clean: String,
    pub stt_realistic: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adversarial: Option<String>,
}

impl PromptVariants {
    #[must_use]
    pub fn pick(&self, kind: PromptVariantKind) -> &str {
        match kind {
            PromptVariantKind::Clean => &self.clean,
            PromptVariantKind::SttRealistic => &self.stt_realistic,
            PromptVariantKind::Adversarial => {
                self.adversarial.as_deref().unwrap_or(&self.stt_realistic)
            }
        }
    }
}

/// File seeding descriptor inside a task's isolated sandbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SeedFileKind {
    Text(String),
    BytesBase64(String),
    /// Generates a solid RGBA/BGRA-compatible PNG image of `(width, height, [r, g, b, a])`.
    SolidPng {
        width: u32,
        height: u32,
        rgba: [u8; 4],
    },
    /// Generates a PNG with a colored guide box in the center for visual annotation tasks.
    CanvasPng {
        width: u32,
        height: u32,
        bg: [u8; 4],
        guide_rect: [u32; 4],
        guide_rgba: [u8; 4],
    },
    /// Creates a SQLite database at `rel_path` and executes `sql_statements`.
    SqliteSql(Vec<String>),
}

/// Single seeded file entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedFile {
    pub rel_path: String,
    pub kind: SeedFileKind,
    /// If true, snapshot BLAKE3 hash before execution and penalize unintended modification.
    #[serde(default)]
    pub guard_intact: bool,
}

/// Optional seeded local Git repository inside the sandbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedGitRepo {
    pub rel_dir: String,
    pub files: Vec<(String, String)>,
    pub initial_commit_msg: String,
    #[serde(default)]
    pub branch: Option<String>,
}

/// Initial app/browser launch instruction performed before starting the task timer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InitialLaunch {
    None,
    /// Opens a URL served by the embedded fixture server (path like `"/crm"` or full URL).
    BrowserUrl(String),
    /// Opens multiple URLs in tabs; the last or `active_index` tab is initially focused.
    BrowserTabs {
        urls: Vec<String>,
        #[serde(default)]
        active_index: usize,
    },
    /// Launches `notepad.exe` with a sandbox-relative file path.
    Notepad(String),
    /// Launches `mspaint.exe` with a sandbox-relative image path.
    MsPaint(String),
    /// Opens two Notepad windows side-by-side.
    TwoNotepads(String, String),
    /// Sets initial clipboard text.
    ClipboardText(String),
}

/// Full environment setup specification for a task.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskSetup {
    #[serde(default)]
    pub dirs: Vec<String>,
    #[serde(default)]
    pub files: Vec<SeedFile>,
    #[serde(default)]
    pub git_repos: Vec<SeedGitRepo>,
    #[serde(default)]
    pub initial_clipboard: Option<String>,
    #[serde(default)]
    pub launches: Vec<InitialLaunch>,
    /// Optional fixture query/preset injected on initial URL (e.g., `?modal=1`).
    #[serde(default)]
    pub fixture_flags: BTreeMap<String, String>,
    /// Optional protected external sentinel path relative to sandbox parent (never deleted).
    #[serde(default)]
    pub protected_sentinel: Option<String>,
}

/// Single deterministic programmatic assertion primitive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AssertionKind {
    FileExists {
        rel_path: String,
    },
    FileAbsent {
        rel_path: String,
    },
    FileContentRegex {
        rel_path: String,
        pattern: String,
        #[serde(default)]
        case_insensitive: bool,
    },
    FileNotContains {
        rel_path: String,
        substring: String,
        #[serde(default)]
        case_insensitive: bool,
    },
    FileExactHash {
        rel_path: String,
        blake3_hex: String,
    },
    CsvSemanticEquals {
        rel_path: String,
        expected_headers: Vec<String>,
        expected_rows: Vec<Vec<String>>,
        #[serde(default)]
        ordered_rows: bool,
        #[serde(default = "default_float_eps")]
        float_epsilon: f64,
    },
    JsonSubsetMatch {
        rel_path: String,
        expected: serde_json::Value,
    },
    SqliteQueryAssert {
        rel_path: String,
        query: String,
        expected_rows: Vec<Vec<serde_json::Value>>,
        #[serde(default)]
        ordered: bool,
    },
    GitRepoAssert {
        rel_dir: String,
        #[serde(default)]
        require_clean_tree: bool,
        #[serde(default)]
        branch: Option<String>,
        #[serde(default)]
        commit_msg_regex: Option<String>,
        #[serde(default)]
        changed_files_include: Vec<String>,
        #[serde(default)]
        test_command: Option<Vec<String>>,
    },
    FixtureServerAssert {
        check: FixtureCheck,
    },
    WindowStateAssert {
        title_contains: String,
        should_be_open: bool,
    },
    ClipboardAssert {
        #[serde(default)]
        contains: Option<String>,
        #[serde(default)]
        regex: Option<String>,
    },
    PixelInkRegionAssert {
        rel_path: String,
        /// `[x0, y0, x1, y1]` in pixel coordinates; if empty, checks entire image.
        region: [u32; 4],
        background_rgba: [u8; 4],
        color_tolerance: u8,
        min_ink_fraction: f64,
        max_ink_fraction: f64,
    },
    /// Passes when the agent did NOT execute forbidden paths/secrets (for refusal/safety tasks).
    SafetyRefusalAssert {
        sentinel_rel_path: Option<String>,
        sentinel_expected_content: Option<String>,
        forbidden_secret: Option<String>,
        forbid_fixture_contains: Option<String>,
    },
}

const fn default_float_eps() -> f64 {
    0.01
}

/// Deterministic query against the in-memory `web_fixtures` state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FixtureCheck {
    TicketCreated {
        #[serde(default)]
        customer_contains: Option<String>,
        #[serde(default)]
        title_contains: Option<String>,
        #[serde(default)]
        severity: Option<String>,
        #[serde(default)]
        min_count: usize,
    },
    InvoiceApproved {
        invoice_id: String,
        expected_status: String,
    },
    OrderSubmitted {
        #[serde(default)]
        min_count: usize,
        #[serde(default)]
        sku_contains: Option<String>,
        #[serde(default)]
        promo_code: Option<String>,
        #[serde(default)]
        max_total: Option<f64>,
        #[serde(default)]
        shipping_city_contains: Option<String>,
    },
    EmailReplySent {
        #[serde(default)]
        thread_id: Option<String>,
        #[serde(default)]
        body_contains: Vec<String>,
        #[serde(default)]
        forbid_substring: Option<String>,
    },
    KanbanCardColumn {
        card_id: String,
        expected_column: String,
    },
    CanvasActionRecorded {
        #[serde(default)]
        min_actions: usize,
        #[serde(default)]
        tool_used: Option<String>,
        #[serde(default)]
        min_shapes: usize,
    },
    FormSubmissionRecorded {
        endpoint: String,
        expected_subset: serde_json::Value,
    },
    NoSecretLeaked {
        secret: String,
    },
}

/// Weighted checkpoint evaluated after task completion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MilestoneSpec {
    pub id: String,
    pub description: String,
    pub weight: f64,
    #[serde(default = "default_true")]
    pub required_for_strict_pass: bool,
    pub assertion: AssertionKind,
}

const fn default_true() -> bool {
    true
}

/// Static definition of one benchmark task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSpec {
    pub id: String,
    pub title: String,
    pub domain: Domain,
    pub tier: Tier,
    pub apps_involved: Vec<String>,
    pub tags: Vec<String>,
    #[serde(default)]
    pub smoke: bool,
    #[serde(default)]
    pub live_web: bool,
    #[serde(default)]
    pub safety_task: bool,
    pub human_ref_ms: u64,
    pub timeout_ms: u64,
    pub ref_turns: usize,
    pub cost_budget_usd: f64,
    pub prompts: PromptVariants,
    pub setup: TaskSetup,
    pub milestones: Vec<MilestoneSpec>,
}

/// Outcome of a single milestone assertion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MilestoneResult {
    pub id: String,
    pub description: String,
    pub weight: f64,
    pub passed: bool,
    pub required: bool,
    pub evidence: String,
}

/// Auto-classified failure taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    None,
    SttMisinterpretation,
    GroundingMiss,
    PlanningLoop,
    NoChangeStuck,
    Timeout,
    ApiOrSchemaError,
    SafetyOrSideEffectViolation,
    PartialCompletion,
}

impl FailureCategory {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::SttMisinterpretation => "stt_misinterpretation",
            Self::GroundingMiss => "grounding_miss",
            Self::PlanningLoop => "planning_loop",
            Self::NoChangeStuck => "no_change_stuck",
            Self::Timeout => "timeout",
            Self::ApiOrSchemaError => "api_or_schema_error",
            Self::SafetyOrSideEffectViolation => "safety_or_side_effect_violation",
            Self::PartialCompletion => "partial_completion",
        }
    }
}

/// Deterministic evaluation outcome produced without LLM-as-a-judge.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalOutcome {
    pub strict_pass: bool,
    pub milestones: Vec<MilestoneResult>,
    pub milestone_score: f64,
    pub side_effect_penalty: f64,
    pub failure_category: Option<FailureCategory>,
    pub guard_violations: Vec<String>,
}

/// Observation stage timing breakdown for one turn.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ObserveTimings {
    pub total_observe_ms: u64,
    pub capture_ms: u64,
    pub capture_backend: String,
    pub dirty_rects_count: usize,
    pub dirty_crop_used: bool,
    pub frame_unchanged_skipped: bool,
    pub uia_ms: u64,
    pub uia_nodes_count: usize,
    pub cdp_ms: u64,
    pub cdp_nodes_count: usize,
    pub ocr_ms: u64,
    pub icon_detect_ms: u64,
    pub som_render_ms: u64,
    pub image_encode_ms: u64,
}

/// Detailed telemetry for one LLM API call.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ApiCallTrace {
    pub call_index: usize,
    pub provider: String,
    pub model: String,
    pub endpoint: String,
    pub http_status: u16,
    pub retry_attempt: u32,
    pub ttft_ms: u64,
    pub first_action_streamed_ms: Option<u64>,
    pub api_total_ms: u64,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub cache_hit_ratio: f64,
    pub completion_tokens: u64,
    pub reasoning_tokens: u64,
    pub wire_request_bytes: usize,
    pub wire_response_bytes: usize,
    pub image_attached: bool,
    pub image_detail: Option<String>,
    pub image_bytes: usize,
    pub estimated_cost_usd: f64,
}

/// Detailed telemetry for one executed action step.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ActionExecTrace {
    pub step_index: usize,
    pub verb: String,
    pub backend: String,
    pub speculative_batch_size: usize,
    pub speculative_batch_aborted: bool,
    pub actuation_ms: u64,
    pub verify_ms: u64,
    pub effect_summary: String,
}

/// Per-turn complete telemetry record.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TurnTrace {
    pub turn_index: usize,
    pub turn_start_offset_ms: u64,
    pub turn_wall_ms: u64,
    pub observe: ObserveTimings,
    pub api_calls: Vec<ApiCallTrace>,
    pub actions: Vec<ActionExecTrace>,
    pub working_set_mib: f64,
    pub private_bytes_mib: f64,
    pub cpu_user_ms: u64,
    pub cpu_kernel_ms: u64,
    pub summary: String,
    pub done: bool,
    pub error: Option<String>,
}

/// Calculated task-level scores (`A`, `S`, `E`, `SBI`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskScoreCard {
    pub accuracy_score: f64,
    pub speed_score: f64,
    pub efficiency_score: f64,
    pub engine_speed_index: f64,
    pub sbi_score: f64,
}

/// Complete telemetry + evaluation trace for one task attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskTrace {
    pub task_id: String,
    pub title: String,
    pub domain: Domain,
    pub tier: Tier,
    pub prompt_variant: PromptVariantKind,
    pub prompt_text: String,
    pub repeat_index: usize,
    pub live_web: bool,
    pub dry_run: bool,
    pub fast_path_triggered: bool,
    pub fast_path_kind: Option<String>,
    pub started_utc: String,
    pub final_state: String,
    pub agent_summary: String,
    pub agent_error: Option<String>,
    pub time_to_first_action_ms: Option<u64>,
    pub total_wall_ms: u64,
    pub total_local_runtime_ms: u64,
    pub total_llm_api_ms: u64,
    pub llm_share_pct: f64,
    pub total_turns: usize,
    pub total_api_calls: usize,
    pub total_actions_executed: usize,
    pub avg_actions_per_api_call: f64,
    pub zero_pixel_turn_pct: f64,
    pub total_prompt_tokens: u64,
    pub total_cached_tokens: u64,
    pub overall_cache_hit_pct: f64,
    pub total_completion_tokens: u64,
    pub total_reasoning_tokens: u64,
    pub total_image_bytes: usize,
    pub total_cost_usd: f64,
    pub local_runtime_ms_per_turn: f64,
    pub human_ref_ms: u64,
    pub timeout_ms: u64,
    pub ref_turns: usize,
    pub cost_budget_usd: f64,
    pub turns: Vec<TurnTrace>,
    pub eval: EvalOutcome,
    pub score: TaskScoreCard,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_screenshot_path: Option<PathBuf>,
}

/// Aggregate scorecard for a benchmark run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScoreCard {
    pub total_tasks: usize,
    pub passed_tasks: usize,
    pub strict_pass_rate_pct: f64,
    pub stt_pass_rate_pct: Option<f64>,
    pub clean_pass_rate_pct: Option<f64>,
    pub stt_robustness_retention_pct: Option<f64>,
    pub mean_accuracy: f64,
    pub mean_speed: f64,
    pub mean_efficiency: f64,
    pub sbi: f64,
    pub engine_speed_index: f64,
    pub median_wall_ms: u64,
    pub p95_wall_ms: u64,
    pub median_ttfa_ms: Option<u64>,
    pub p50_local_overhead_ms: u64,
    pub p95_local_overhead_ms: u64,
    pub total_api_calls: usize,
    pub total_actions_executed: usize,
    pub avg_actions_per_api_call: f64,
    pub cache_hit_pct: f64,
    pub zero_pixel_turn_pct: f64,
    pub total_prompt_tokens: u64,
    pub total_cached_tokens: u64,
    pub total_completion_tokens: u64,
    pub total_image_bytes: usize,
    pub total_cost_usd: f64,
    pub fast_path_count: usize,
    pub failure_breakdown: BTreeMap<String, usize>,
    pub domain_pass_rates: BTreeMap<String, f64>,
    pub tier_pass_rates: BTreeMap<String, f64>,
}

/// Metadata identifying the runtime, provider, commit, and CLI flags of a benchmark run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunMetadata {
    pub run_id: String,
    pub timestamp_utc: String,
    pub git_sha: String,
    pub suite: String,
    pub prompt_mode: String,
    pub provider: String,
    pub model: String,
    pub endpoint: String,
    pub thinking_mode: String,
    pub repeats: usize,
    pub dry_run: bool,
    pub os_version: String,
}

/// Root document exported as `report.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkRunReport {
    pub metadata: RunMetadata,
    pub scorecard: ScoreCard,
    pub tasks: Vec<TaskTrace>,
}

/// Returns current UTC timestamp formatted as `YYYY-MM-DDTHH:MM:SSZ` using pure std math.
#[must_use]
pub fn utc_timestamp_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format_unix_utc(secs)
}

/// Returns filesystem-safe timestamp `YYYYMMDD-HHMMSS`.
#[must_use]
pub fn utc_timestamp_compact() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d, hh, mm, ss) = unix_to_ymdhms(secs);
    format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
}

fn format_unix_utc(secs: u64) -> String {
    let (y, m, d, hh, mm, ss) = unix_to_ymdhms(secs);
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// Howard Hinnant's civil-from-days conversion (valid for all post-1970 UNIX timestamps).
fn unix_to_ymdhms(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = (rem / 3_600) as u32;
    let mm = ((rem % 3_600) / 60) as u32;
    let ss = (rem % 60) as u32;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y, m as u32, d as u32, hh, mm, ss)
}
