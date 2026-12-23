#![forbid(unsafe_code)]
//! Persistent SQLite storage for sessions, tasks, actions, approvals, config metadata, and workflows.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};
use seadive_core::{
    ActionId, ActionKind, ActionStep, AppConfig, CoreError, PermissionClass, TaskState,
    default_config_path, is_secret_key_name,
};
use seadive_safety::{AuditEntry, redact_secrets};
use serde::{Deserialize, Serialize};
use thiserror::Error;

const LATEST_SCHEMA_VERSION: u32 = 3;
const BUSY_TIMEOUT_MS: u64 = 5_000;
const MAX_BUSY_RETRIES: usize = 8;

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

/// Errors emitted by persistent memory storage and workflow validation.
#[derive(Debug, Error)]
pub enum MemoryError {
    /// Underlying SQLite error.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// JSON serialization/deserialization error.
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    /// Invalid input or secret policy violation.
    #[error("memory validation error: {0}")]
    Validation(String),

    /// Core domain validation error.
    #[error(transparent)]
    Core(#[from] CoreError),

    /// Schema migration or compatibility error.
    #[error("migration failed: {0}")]
    MigrationFailed(String),

    /// Requested record was not found.
    #[error("not found: {0}")]
    NotFound(String),

    /// Workflow with that name already exists.
    #[error("workflow already exists: {0}")]
    DuplicateWorkflow(String),

    /// Filesystem I/O error preparing database storage.
    #[error("database I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Recorded execution session (`SPEC.md` §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRecord {
    pub id: String,
    pub started_at_ms: u64,
    pub ended_at_ms: Option<u64>,
    pub mode: String,
    pub metadata_json: String,
}

/// Recorded authorization decision (`SPEC.md` §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub action_id: ActionId,
    pub fingerprint: String,
    pub decision: String,
    pub reason: Option<String>,
    pub decided_at_ms: u64,
}

/// Stored task execution summary (`SPEC.md` §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: i64,
    pub session_id: String,
    pub instruction: String,
    pub summary: Option<String>,
    pub final_state: String,
    pub created_at_ms: u64,
    pub completed_at_ms: Option<u64>,
    pub error: Option<String>,
    /// Persisted v3 runtime telemetry (tokens, cache hits, stage timings, payload sizes).
    #[serde(default)]
    pub telemetry: TaskTelemetryRecord,
}

/// Stored executed action record (`SPEC.md` §12, §11.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRecord {
    pub id: i64,
    pub task_id: i64,
    pub step_order: usize,
    pub action_id: u64,
    pub permission_class: String,
    pub target: String,
    pub fingerprint: String,
    pub authorization_result: String,
    pub outcome: String,
    pub verified: bool,
    pub timestamp_ms: u64,
}

/// Aggregated timing, token, and payload telemetry persisted alongside a task record (`v3`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTelemetryRecord {
    pub started_at_ms: Option<u64>,
    pub turns_executed: usize,
    pub model_name: Option<String>,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub completion_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_llm_ms: u64,
    pub total_observe_ms: u64,
    pub total_som_ms: u64,
    pub total_encode_ms: u64,
    pub total_wire_bytes: u64,
    pub total_image_bytes: u64,
}

impl TaskTelemetryRecord {
    /// Returns fraction of prompt tokens served from provider prefix cache (`0.0..=1.0`).
    #[must_use]
    pub fn cache_hit_ratio(&self) -> f64 {
        if self.prompt_tokens == 0 {
            0.0
        } else {
            (self.cached_tokens.min(self.prompt_tokens) as f64) / (self.prompt_tokens as f64)
        }
    }

    /// Returns average LLM latency per executed turn in milliseconds.
    #[must_use]
    pub fn ms_per_turn(&self) -> f64 {
        if self.turns_executed == 0 {
            0.0
        } else {
            (self.total_llm_ms as f64) / (self.turns_executed as f64)
        }
    }

    /// Returns an estimated task cost in USD using conservative flash-tier pricing
    /// (`$0.30/1M` uncached input, `$0.03/1M` cached input, `$2.50/1M` output+reasoning).
    #[must_use]
    pub fn estimated_cost_usd(&self) -> f64 {
        let uncached = self.prompt_tokens.saturating_sub(self.cached_tokens) as f64;
        let cached = self.cached_tokens as f64;
        let out = self.completion_tokens.saturating_add(self.reasoning_tokens) as f64;
        (uncached * 0.30 + cached * 0.03 + out * 2.50) / 1_000_000.0
    }
}

/// Complete persisted record of a task together with its actions and approvals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDetail {
    pub task: TaskRecord,
    pub actions: Vec<ActionRecord>,
    pub approvals: Vec<ApprovalRecord>,
}

/// Workflow step coupled with optional precondition assertions checked prior to replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowStepSpec {
    pub step: ActionStep,
    pub expected_window_title: Option<String>,
    pub required_process: Option<String>,
    pub required_path: Option<PathBuf>,
}

/// Input definition used when recording a reusable workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowDefinition {
    pub name: String,
    pub description: String,
    pub steps: Vec<WorkflowStepSpec>,
}

/// Persisted workflow record loaded from SQLite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowRecord {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub last_run_at_ms: Option<u64>,
    pub steps: Vec<WorkflowStepSpec>,
}

/// Live desktop/filesystem environment snapshot used to validate workflow preconditions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowPreconditionContext {
    pub visible_window_titles: Vec<String>,
    pub running_processes: Vec<String>,
    pub verify_filesystem_paths: bool,
}

/// Outcome of validating a stored workflow before replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowValidationReport {
    pub passed: bool,
    pub failures: Vec<String>,
    pub modifying_step_count: usize,
}

/// Retention limits governing historical task/session cleanup (`M5.9`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetentionPolicy {
    pub max_sessions: Option<usize>,
    pub max_tasks: Option<usize>,
    pub max_age_ms: Option<u64>,
}

/// Summary of deleted records during [`MemoryStore::prune`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneStats {
    pub deleted_sessions: usize,
    pub deleted_tasks: usize,
}

/// Resolves the SQLite database file path from [`AppConfig`].
#[must_use]
pub fn default_database_path(config: &AppConfig) -> PathBuf {
    if let Some(dir) = &config.paths.data_dir {
        return dir.join("seadive.db");
    }
    if let Some(cfg_path) = default_config_path()
        && let Some(parent) = cfg_path.parent()
    {
        return parent.join("seadive.db");
    }
    PathBuf::from("seadive.db")
}

/// SQLite-backed persistent store for Seadive memory entities (`SPEC.md` §12).
pub struct MemoryStore {
    conn: Mutex<Connection>,
}

fn now_utc_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn to_sql_i64(val: u64) -> i64 {
    i64::try_from(val).unwrap_or(i64::MAX)
}

fn from_sql_u64(val: i64) -> u64 {
    u64::try_from(val).unwrap_or(0)
}

fn is_sqlite_busy(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == ErrorCode::DatabaseBusy || f.code == ErrorCode::DatabaseLocked
    )
}

fn retry_busy<T, F>(mut op: F) -> Result<T, MemoryError>
where
    F: FnMut() -> Result<T, MemoryError>,
{
    for attempt in 0..=MAX_BUSY_RETRIES {
        match op() {
            Ok(val) => return Ok(val),
            Err(MemoryError::Sqlite(ref err))
                if is_sqlite_busy(err) && attempt < MAX_BUSY_RETRIES =>
            {
                std::thread::sleep(Duration::from_millis(10 * (attempt as u64 + 1)));
            }
            Err(err) => return Err(err),
        }
    }
    unreachable!("loop always returns before exhausting MAX_BUSY_RETRIES")
}

fn redact_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(s) => {
            if let std::borrow::Cow::Owned(redacted) = seadive_safety::redact_secrets_cow(s) {
                *s = redacted;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                redact_json_value(item);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_secret_key_name(k) {
                    *v = serde_json::Value::String("[REDACTED]".to_string());
                } else {
                    redact_json_value(v);
                }
            }
        }
        _ => {}
    }
}

fn json_leaf_has_secret(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::String(s) => {
            matches!(
                seadive_safety::redact_secrets_cow(s),
                std::borrow::Cow::Owned(_)
            )
        }
        serde_json::Value::Array(items) => items.iter().any(json_leaf_has_secret),
        serde_json::Value::Object(map) => map.values().any(json_leaf_has_secret),
        _ => false,
    }
}

fn configure_and_migrate(conn: &mut Connection) -> Result<(), MemoryError> {
    conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 67108864;
         PRAGMA cache_size = -16384;",
    )?;

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
             version INTEGER PRIMARY KEY,
             name TEXT NOT NULL,
             applied_at_ms INTEGER NOT NULL
         );",
    )?;

    let current_version: u32 = tx
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )
        .map_err(|e| MemoryError::MigrationFailed(e.to_string()))?;

    if current_version > LATEST_SCHEMA_VERSION {
        return Err(MemoryError::MigrationFailed(format!(
            "database schema version {current_version} is newer than supported version {LATEST_SCHEMA_VERSION}"
        )));
    }

    if current_version < 1 {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS sessions (
                 id TEXT PRIMARY KEY,
                 started_at_ms INTEGER NOT NULL,
                 ended_at_ms INTEGER,
                 mode TEXT NOT NULL,
                 metadata_json TEXT NOT NULL
             );

             CREATE TABLE IF NOT EXISTS tasks (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
                 instruction TEXT NOT NULL,
                 summary TEXT,
                 final_state TEXT NOT NULL,
                 created_at_ms INTEGER NOT NULL,
                 completed_at_ms INTEGER,
                 error TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_tasks_session_created ON tasks(session_id, created_at_ms DESC);

             CREATE TABLE IF NOT EXISTS actions (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                 step_order INTEGER NOT NULL,
                 action_id INTEGER NOT NULL,
                 permission_class TEXT NOT NULL,
                 target TEXT NOT NULL,
                 fingerprint TEXT NOT NULL,
                 authorization_result TEXT NOT NULL,
                 outcome TEXT NOT NULL,
                 verified INTEGER NOT NULL,
                 timestamp_ms INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_actions_task_order ON actions(task_id, step_order);

             CREATE TABLE IF NOT EXISTS approvals (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 task_id INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                 action_id INTEGER NOT NULL,
                 fingerprint TEXT NOT NULL,
                 decision TEXT NOT NULL,
                 reason TEXT,
                 decided_at_ms INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_approvals_task ON approvals(task_id);

             CREATE TABLE IF NOT EXISTS workflows (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL UNIQUE,
                 description TEXT NOT NULL,
                 created_at_ms INTEGER NOT NULL,
                 updated_at_ms INTEGER NOT NULL,
                 last_run_at_ms INTEGER
             );

             CREATE TABLE IF NOT EXISTS workflow_steps (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 workflow_id INTEGER NOT NULL REFERENCES workflows(id) ON DELETE CASCADE,
                 step_order INTEGER NOT NULL,
                 step_json TEXT NOT NULL,
                 expected_window_title TEXT,
                 required_process TEXT,
                 required_path TEXT,
                 UNIQUE(workflow_id, step_order)
             );

             CREATE TABLE IF NOT EXISTS config_metadata (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_at_ms INTEGER NOT NULL
             );",
        )
        .map_err(|e| MemoryError::MigrationFailed(e.to_string()))?;

        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
            params![1_u32, "initial_schema", to_sql_i64(now_utc_ms())],
        )
        .map_err(|e| MemoryError::MigrationFailed(e.to_string()))?;
    }

    if current_version < 2 {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS icon_labels (
                 process_name TEXT NOT NULL,
                 icon_hash TEXT NOT NULL,
                 label TEXT NOT NULL,
                 hit_count INTEGER NOT NULL DEFAULT 1,
                 updated_at_ms INTEGER NOT NULL,
                 PRIMARY KEY (process_name, icon_hash)
             );
             CREATE INDEX IF NOT EXISTS idx_icon_labels_proc ON icon_labels(process_name, hit_count DESC, updated_at_ms DESC);",
        )
        .map_err(|e| MemoryError::MigrationFailed(e.to_string()))?;

        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
            params![2_u32, "icon_labels_cache", to_sql_i64(now_utc_ms())],
        )
        .map_err(|e| MemoryError::MigrationFailed(e.to_string()))?;
    }

    if current_version < 3 {
        tx.execute_batch(
            "ALTER TABLE tasks ADD COLUMN turns_executed INTEGER;
             ALTER TABLE tasks ADD COLUMN model_name TEXT;
             ALTER TABLE tasks ADD COLUMN prompt_tokens INTEGER;
             ALTER TABLE tasks ADD COLUMN cached_tokens INTEGER;
             ALTER TABLE tasks ADD COLUMN completion_tokens INTEGER;
             ALTER TABLE tasks ADD COLUMN reasoning_tokens INTEGER;
             ALTER TABLE tasks ADD COLUMN total_llm_ms INTEGER;
             ALTER TABLE tasks ADD COLUMN total_observe_ms INTEGER;
             ALTER TABLE tasks ADD COLUMN total_som_ms INTEGER;
             ALTER TABLE tasks ADD COLUMN total_encode_ms INTEGER;
             ALTER TABLE tasks ADD COLUMN total_wire_bytes INTEGER;
             ALTER TABLE tasks ADD COLUMN total_image_bytes INTEGER;",
        )
        .map_err(|e| MemoryError::MigrationFailed(e.to_string()))?;

        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
            params![3_u32, "task_telemetry", to_sql_i64(now_utc_ms())],
        )
        .map_err(|e| MemoryError::MigrationFailed(e.to_string()))?;
    }

    tx.commit()?;
    Ok(())
}

impl MemoryStore {
    /// Opens (or creates) a SQLite database file at `path` and applies schema migrations.
    pub fn open(path: &Path) -> Result<Self, MemoryError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(path)?;
        retry_busy(|| configure_and_migrate(&mut conn))?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Opens an in-memory SQLite store with schema migrations applied.
    pub fn open_in_memory() -> Result<Self, MemoryError> {
        let mut conn = Connection::open_in_memory()?;
        configure_and_migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, MemoryError> {
        self.conn
            .lock()
            .map_err(|_| MemoryError::Validation("memory store mutex poisoned".to_string()))
    }

    /// Returns the highest applied schema migration version.
    pub fn schema_version(&self) -> Result<u32, MemoryError> {
        let conn = self.lock_conn()?;
        let ver: u32 = conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
        Ok(ver)
    }

    /// Starts and persists a new session record.
    pub fn begin_session(
        &self,
        mode: &str,
        metadata_json: &str,
    ) -> Result<SessionRecord, MemoryError> {
        let mode_trimmed = mode.trim();
        if mode_trimmed.is_empty() {
            return Err(MemoryError::Validation(
                "session mode must not be empty".to_string(),
            ));
        }
        let mut parsed: serde_json::Value = serde_json::from_str(metadata_json)?;
        redact_json_value(&mut parsed);
        let sanitized_meta = serde_json::to_string(&parsed)?;

        let ts = now_utc_ms();
        let seq = SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("sess-{ts}-{}-{seq}", std::process::id());

        retry_busy(|| {
            let conn = self.lock_conn()?;
            conn.execute(
                "INSERT INTO sessions (id, started_at_ms, ended_at_ms, mode, metadata_json)
                 VALUES (?1, ?2, NULL, ?3, ?4)",
                params![&id, to_sql_i64(ts), mode_trimmed, &sanitized_meta],
            )?;
            Ok(())
        })?;

        Ok(SessionRecord {
            id,
            started_at_ms: ts,
            ended_at_ms: None,
            mode: mode_trimmed.to_string(),
            metadata_json: sanitized_meta,
        })
    }

    /// Marks an active session as ended with the current UTC timestamp.
    pub fn end_session(&self, session_id: &str) -> Result<(), MemoryError> {
        let ts = now_utc_ms();
        retry_busy(|| {
            let conn = self.lock_conn()?;
            let updated = conn.execute(
                "UPDATE sessions SET ended_at_ms = ?1 WHERE id = ?2 AND ended_at_ms IS NULL",
                params![to_sql_i64(ts), session_id],
            )?;
            if updated == 0 {
                let exists: Option<i64> = conn
                    .query_row(
                        "SELECT 1 FROM sessions WHERE id = ?1",
                        params![session_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    return Err(MemoryError::NotFound(format!("session `{session_id}`")));
                }
            }
            Ok(())
        })
    }

    /// Fetches a session by ID.
    pub fn get_session(&self, session_id: &str) -> Result<SessionRecord, MemoryError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, started_at_ms, ended_at_ms, mode, metadata_json FROM sessions WHERE id = ?1",
            params![session_id],
            map_session_row,
        )
        .optional()?
        .ok_or_else(|| MemoryError::NotFound(format!("session `{session_id}`")))
    }

    /// Lists most recent sessions up to `limit`.
    pub fn list_sessions(&self, limit: usize) -> Result<Vec<SessionRecord>, MemoryError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, started_at_ms, ended_at_ms, mode, metadata_json
             FROM sessions
             ORDER BY started_at_ms DESC, rowid DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![to_sql_i64(limit as u64)], map_session_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Persists a completed or failed task together with its actions and approval records atomically.
    #[allow(clippy::too_many_arguments)]
    pub fn record_task_execution(
        &self,
        session_id: &str,
        instruction: &str,
        summary: Option<&str>,
        final_state: TaskState,
        audit: &[AuditEntry],
        approvals: &[ApprovalRecord],
        error: Option<&str>,
    ) -> Result<i64, MemoryError> {
        self.record_task_execution_with_telemetry(
            session_id,
            instruction,
            summary,
            final_state,
            audit,
            approvals,
            error,
            None,
        )
    }

    /// Persists a task execution with optional real start time, token usage, and stage timings.
    #[allow(clippy::too_many_arguments)]
    pub fn record_task_execution_with_telemetry(
        &self,
        session_id: &str,
        instruction: &str,
        summary: Option<&str>,
        final_state: TaskState,
        audit: &[AuditEntry],
        approvals: &[ApprovalRecord],
        error: Option<&str>,
        telemetry: Option<&TaskTelemetryRecord>,
    ) -> Result<i64, MemoryError> {
        if instruction.trim().is_empty() {
            return Err(MemoryError::Validation(
                "task instruction must not be empty".to_string(),
            ));
        }

        let finished_at = now_utc_ms();
        let created_at = telemetry
            .and_then(|t| t.started_at_ms)
            .filter(|&ts| ts > 0 && ts <= finished_at)
            .unwrap_or(finished_at);
        let completed_at = if final_state.is_terminal() {
            Some(to_sql_i64(finished_at))
        } else {
            None
        };
        let clean_instruction = redact_secrets(instruction);
        let clean_summary = summary.map(redact_secrets);
        let clean_error = error.map(redact_secrets);
        let state_str = final_state.to_string();
        let t_turns = telemetry.map(|t| to_sql_i64(t.turns_executed as u64));
        let t_model = telemetry.and_then(|t| t.model_name.as_deref());
        let t_in = telemetry.map(|t| to_sql_i64(t.prompt_tokens));
        let t_cache = telemetry.map(|t| to_sql_i64(t.cached_tokens));
        let t_out = telemetry.map(|t| to_sql_i64(t.completion_tokens));
        let t_think = telemetry.map(|t| to_sql_i64(t.reasoning_tokens));
        let t_llm = telemetry.map(|t| to_sql_i64(t.total_llm_ms));
        let t_obs = telemetry.map(|t| to_sql_i64(t.total_observe_ms));
        let t_som = telemetry.map(|t| to_sql_i64(t.total_som_ms));
        let t_enc = telemetry.map(|t| to_sql_i64(t.total_encode_ms));
        let t_wire = telemetry.map(|t| to_sql_i64(t.total_wire_bytes));
        let t_img = telemetry.map(|t| to_sql_i64(t.total_image_bytes));

        retry_busy(|| {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "INSERT INTO tasks (
                     session_id, instruction, summary, final_state, created_at_ms, completed_at_ms, error,
                     turns_executed, model_name, prompt_tokens, cached_tokens, completion_tokens,
                     reasoning_tokens, total_llm_ms, total_observe_ms, total_som_ms, total_encode_ms,
                     total_wire_bytes, total_image_bytes
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
                params![
                    session_id,
                    &clean_instruction,
                    clean_summary.as_deref(),
                    &state_str,
                    to_sql_i64(created_at),
                    completed_at,
                    clean_error.as_deref(),
                    t_turns,
                    t_model,
                    t_in,
                    t_cache,
                    t_out,
                    t_think,
                    t_llm,
                    t_obs,
                    t_som,
                    t_enc,
                    t_wire,
                    t_img,
                ],
            )?;
            let task_id = tx.last_insert_rowid();

            {
                let mut action_stmt = tx.prepare_cached(
                    "INSERT INTO actions (
                         task_id, step_order, action_id, permission_class, target,
                         fingerprint, authorization_result, outcome, verified, timestamp_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )?;
                for (order, entry) in audit.iter().enumerate() {
                    action_stmt.execute(params![
                        task_id,
                        to_sql_i64(order as u64),
                        to_sql_i64(entry.action_id.0),
                        entry.category.to_string(),
                        redact_secrets(&entry.target),
                        &entry.fingerprint,
                        &entry.authorization_result,
                        redact_secrets(&entry.outcome),
                        i64::from(entry.verified),
                        to_sql_i64(entry.timestamp_ms),
                    ])?;
                }
            }

            {
                let mut approval_stmt = tx.prepare_cached(
                    "INSERT INTO approvals (
                         task_id, action_id, fingerprint, decision, reason, decided_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for approval in approvals {
                    let clean_reason = approval.reason.as_deref().map(redact_secrets);
                    approval_stmt.execute(params![
                        task_id,
                        to_sql_i64(approval.action_id.0),
                        &approval.fingerprint,
                        &approval.decision,
                        clean_reason.as_deref(),
                        to_sql_i64(approval.decided_at_ms),
                    ])?;
                }
            }

            tx.commit()?;
            Ok(task_id)
        })
    }

    /// Lists most recent tasks up to `limit`.
    pub fn list_recent_tasks(&self, limit: usize) -> Result<Vec<TaskRecord>, MemoryError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, session_id, instruction, summary, final_state, created_at_ms, completed_at_ms, error,
                    turns_executed, model_name, prompt_tokens, cached_tokens, completion_tokens,
                    reasoning_tokens, total_llm_ms, total_observe_ms, total_som_ms, total_encode_ms,
                    total_wire_bytes, total_image_bytes
             FROM tasks
             ORDER BY created_at_ms DESC, id DESC
             LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![to_sql_i64(limit as u64)], map_task_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Retrieves full task detail including ordered actions and approvals.
    pub fn get_task_detail(&self, task_id: i64) -> Result<TaskDetail, MemoryError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let task = tx
            .prepare_cached(
                "SELECT id, session_id, instruction, summary, final_state, created_at_ms, completed_at_ms, error,
                        turns_executed, model_name, prompt_tokens, cached_tokens, completion_tokens,
                        reasoning_tokens, total_llm_ms, total_observe_ms, total_som_ms, total_encode_ms,
                        total_wire_bytes, total_image_bytes
                 FROM tasks WHERE id = ?1",
            )?
            .query_row(params![task_id], map_task_row)
            .optional()?
            .ok_or_else(|| MemoryError::NotFound(format!("task {task_id}")))?;

        let actions = {
            let mut action_stmt = tx.prepare_cached(
                "SELECT id, task_id, step_order, action_id, permission_class, target,
                        fingerprint, authorization_result, outcome, verified, timestamp_ms
                 FROM actions
                 WHERE task_id = ?1
                 ORDER BY step_order ASC, id ASC",
            )?;
            action_stmt
                .query_map(params![task_id], |row| {
                    let step_order_raw: i64 = row.get(2)?;
                    let action_id_raw: i64 = row.get(3)?;
                    let verified_raw: i64 = row.get(9)?;
                    let ts_raw: i64 = row.get(10)?;
                    Ok(ActionRecord {
                        id: row.get(0)?,
                        task_id: row.get(1)?,
                        step_order: usize::try_from(step_order_raw).unwrap_or(0),
                        action_id: from_sql_u64(action_id_raw),
                        permission_class: row.get(4)?,
                        target: row.get(5)?,
                        fingerprint: row.get(6)?,
                        authorization_result: row.get(7)?,
                        outcome: row.get(8)?,
                        verified: verified_raw != 0,
                        timestamp_ms: from_sql_u64(ts_raw),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?
        };

        let approvals = {
            let mut approval_stmt = tx.prepare_cached(
                "SELECT action_id, fingerprint, decision, reason, decided_at_ms
                 FROM approvals
                 WHERE task_id = ?1
                 ORDER BY id ASC",
            )?;
            approval_stmt
                .query_map(params![task_id], |row| {
                    let action_id_raw: i64 = row.get(0)?;
                    let ts_raw: i64 = row.get(4)?;
                    Ok(ApprovalRecord {
                        action_id: ActionId(from_sql_u64(action_id_raw)),
                        fingerprint: row.get(1)?,
                        decision: row.get(2)?,
                        reason: row.get(3)?,
                        decided_at_ms: from_sql_u64(ts_raw),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?
        };

        Ok(TaskDetail {
            task,
            actions,
            approvals,
        })
    }

    /// Returns compact, secret-redacted recent task history lines for prompt context retrieval.
    pub fn recent_context_summaries(&self, limit: usize) -> Result<Vec<String>, MemoryError> {
        let completed_label = TaskState::Completed.to_string();
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT instruction FROM tasks
             WHERE final_state = ?1
             ORDER BY created_at_ms DESC, id DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![completed_label, to_sql_i64(limit as u64)], |row| {
                row.get::<_, String>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .map(|instruction| redact_secrets(&format!("past_completed_task: {instruction}")))
            .collect())
    }

    /// Stores a non-secret configuration metadata entry.
    pub fn set_config_metadata(&self, key: &str, value: &str) -> Result<(), MemoryError> {
        let clean_key = key.trim();
        if clean_key.is_empty() {
            return Err(MemoryError::Validation(
                "config metadata key must not be empty".to_string(),
            ));
        }
        if is_secret_key_name(clean_key) || redact_secrets(value) != value {
            return Err(MemoryError::Validation(format!(
                "refusing to persist potential secret in config_metadata for key `{clean_key}`"
            )));
        }
        let ts = now_utc_ms();
        retry_busy(|| {
            let conn = self.lock_conn()?;
            conn.execute(
                "INSERT INTO config_metadata (key, value, updated_at_ms)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_ms = excluded.updated_at_ms",
                params![clean_key, value, to_sql_i64(ts)],
            )?;
            Ok(())
        })
    }

    /// Retrieves a stored configuration metadata value by key.
    pub fn get_config_metadata(&self, key: &str) -> Result<Option<String>, MemoryError> {
        let clean_key = key.trim();
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT value FROM config_metadata WHERE key = ?1",
            params![clean_key],
            |row| row.get(0),
        )
        .optional()
        .map_err(Into::into)
    }

    /// Atomically validates and stores a reusable workflow definition.
    pub fn record_workflow(
        &self,
        def: &WorkflowDefinition,
        overwrite: bool,
    ) -> Result<WorkflowRecord, MemoryError> {
        let name = def.name.trim();
        if name.is_empty() {
            return Err(MemoryError::Validation(
                "workflow name must not be empty".to_string(),
            ));
        }
        if def.steps.is_empty() {
            return Err(MemoryError::Validation(
                "workflow must include at least one step".to_string(),
            ));
        }

        let mut encoded_steps = Vec::with_capacity(def.steps.len());
        for spec in &def.steps {
            spec.step.action.validate()?;
            let step_val = serde_json::to_value(&spec.step)?;
            if json_leaf_has_secret(&step_val) {
                return Err(MemoryError::Validation(
                    "workflow steps must not embed secret tokens or credentials".to_string(),
                ));
            }
            if spec
                .expected_window_title
                .as_deref()
                .is_some_and(|s| redact_secrets(s) != s)
                || spec
                    .required_process
                    .as_deref()
                    .is_some_and(|s| redact_secrets(s) != s)
            {
                return Err(MemoryError::Validation(
                    "workflow preconditions must not embed secret tokens or credentials"
                        .to_string(),
                ));
            }
            let req_path_str = match &spec.required_path {
                Some(p) => {
                    let s = p.to_str().ok_or_else(|| {
                        MemoryError::Validation(
                            "workflow required_path must be valid UTF-8".to_string(),
                        )
                    })?;
                    if redact_secrets(s) != s {
                        return Err(MemoryError::Validation(
                            "workflow required_path must not embed secret tokens or credentials"
                                .to_string(),
                        ));
                    }
                    Some(s.to_string())
                }
                None => None,
            };
            let step_json = serde_json::to_string(&step_val)?;
            encoded_steps.push((spec, step_json, req_path_str));
        }

        let clean_description = redact_secrets(def.description.trim());
        let ts = now_utc_ms();

        retry_busy(|| {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing: Option<(i64, i64, Option<i64>)> = tx
                .query_row(
                    "SELECT id, created_at_ms, last_run_at_ms FROM workflows WHERE name = ?1",
                    params![name],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;

            let (workflow_id, created_at_ms, last_run_at_ms) = match existing {
                Some((id, created_at, last_run)) if overwrite => {
                    tx.execute(
                        "UPDATE workflows SET description = ?1, updated_at_ms = ?2 WHERE id = ?3",
                        params![&clean_description, to_sql_i64(ts), id],
                    )?;
                    tx.execute(
                        "DELETE FROM workflow_steps WHERE workflow_id = ?1",
                        params![id],
                    )?;
                    (id, from_sql_u64(created_at), last_run.map(from_sql_u64))
                }
                Some(_) => {
                    return Err(MemoryError::DuplicateWorkflow(name.to_string()));
                }
                None => {
                    tx.execute(
                        "INSERT INTO workflows (name, description, created_at_ms, updated_at_ms, last_run_at_ms)
                         VALUES (?1, ?2, ?3, ?4, NULL)",
                        params![name, &clean_description, to_sql_i64(ts), to_sql_i64(ts)],
                    )?;
                    (tx.last_insert_rowid(), ts, None)
                }
            };

            {
                let mut stmt = tx.prepare_cached(
                    "INSERT INTO workflow_steps (
                         workflow_id, step_order, step_json, expected_window_title, required_process, required_path
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for (order, (spec, step_json, req_path_str)) in encoded_steps.iter().enumerate() {
                    stmt.execute(params![
                        workflow_id,
                        to_sql_i64(order as u64),
                        step_json,
                        spec.expected_window_title.as_deref(),
                        spec.required_process.as_deref(),
                        req_path_str.as_deref(),
                    ])?;
                }
            }

            tx.commit()?;
            Ok(WorkflowRecord {
                id: workflow_id,
                name: name.to_string(),
                description: clean_description.clone(),
                created_at_ms,
                updated_at_ms: ts,
                last_run_at_ms,
                steps: def.steps.clone(),
            })
        })
    }

    /// Fetches a recorded workflow by name.
    pub fn get_workflow(&self, name: &str) -> Result<WorkflowRecord, MemoryError> {
        let clean_name = name.trim();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let wf = tx
            .query_row(
                "SELECT id, name, description, created_at_ms, updated_at_ms, last_run_at_ms
                 FROM workflows WHERE name = ?1",
                params![clean_name],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        from_sql_u64(row.get::<_, i64>(3)?),
                        from_sql_u64(row.get::<_, i64>(4)?),
                        row.get::<_, Option<i64>>(5)?.map(from_sql_u64),
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| MemoryError::NotFound(format!("workflow `{clean_name}`")))?;

        let steps = load_workflow_steps(&tx, wf.0)?;
        Ok(WorkflowRecord {
            id: wf.0,
            name: wf.1,
            description: wf.2,
            created_at_ms: wf.3,
            updated_at_ms: wf.4,
            last_run_at_ms: wf.5,
            steps,
        })
    }

    /// Lists stored workflows ordered by most recently updated.
    pub fn list_workflows(&self, limit: usize) -> Result<Vec<WorkflowRecord>, MemoryError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let limit_sql = to_sql_i64(limit as u64);
        let mut records = {
            let mut stmt = tx.prepare_cached(
                "SELECT id, name, description, created_at_ms, updated_at_ms, last_run_at_ms
                 FROM workflows
                 ORDER BY updated_at_ms DESC, id DESC
                 LIMIT ?1",
            )?;
            stmt.query_map(params![limit_sql], |row| {
                Ok(WorkflowRecord {
                    id: row.get::<_, i64>(0)?,
                    name: row.get::<_, String>(1)?,
                    description: row.get::<_, String>(2)?,
                    created_at_ms: from_sql_u64(row.get::<_, i64>(3)?),
                    updated_at_ms: from_sql_u64(row.get::<_, i64>(4)?),
                    last_run_at_ms: row.get::<_, Option<i64>>(5)?.map(from_sql_u64),
                    steps: Vec::new(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
        };

        if records.is_empty() {
            return Ok(records);
        }

        let mut idx_by_id = std::collections::HashMap::with_capacity(records.len());
        for (idx, wf) in records.iter().enumerate() {
            idx_by_id.insert(wf.id, idx);
        }

        let step_rows = {
            let mut step_stmt = tx.prepare_cached(
                "SELECT s.workflow_id, s.step_json, s.expected_window_title, s.required_process, s.required_path
                 FROM workflow_steps s
                 JOIN (
                     SELECT id FROM workflows ORDER BY updated_at_ms DESC, id DESC LIMIT ?1
                 ) top ON s.workflow_id = top.id
                 ORDER BY s.step_order ASC, s.id ASC",
            )?;
            step_stmt
                .query_map(params![limit_sql], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
        };

        for (workflow_id, step_json, expected_window_title, required_process, required_path_raw) in
            step_rows
        {
            if let Some(&idx) = idx_by_id.get(&workflow_id) {
                let step: ActionStep = serde_json::from_str(&step_json)?;
                records[idx].steps.push(WorkflowStepSpec {
                    step,
                    expected_window_title,
                    required_process,
                    required_path: required_path_raw.map(PathBuf::from),
                });
            }
        }
        Ok(records)
    }

    /// Updates `last_run_at_ms` when a workflow is replayed.
    pub fn touch_workflow_last_run(&self, name: &str) -> Result<(), MemoryError> {
        let clean_name = name.trim();
        let ts = now_utc_ms();
        retry_busy(|| {
            let conn = self.lock_conn()?;
            let updated = conn.execute(
                "UPDATE workflows SET last_run_at_ms = ?1 WHERE name = ?2",
                params![to_sql_i64(ts), clean_name],
            )?;
            if updated == 0 {
                return Err(MemoryError::NotFound(format!("workflow `{clean_name}`")));
            }
            Ok(())
        })
    }

    /// Deletes a stored workflow by name.
    pub fn delete_workflow(&self, name: &str) -> Result<(), MemoryError> {
        let clean_name = name.trim();
        retry_busy(|| {
            let conn = self.lock_conn()?;
            let deleted =
                conn.execute("DELETE FROM workflows WHERE name = ?1", params![clean_name])?;
            if deleted == 0 {
                return Err(MemoryError::NotFound(format!("workflow `{clean_name}`")));
            }
            Ok(())
        })
    }

    /// Applies age and count retention limits cleanly to sessions and tasks.
    pub fn prune(&self, now_ms: u64, policy: &RetentionPolicy) -> Result<PruneStats, MemoryError> {
        retry_busy(|| {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let sessions_before: i64 =
                tx.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))?;
            let tasks_before: i64 =
                tx.query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))?;

            if let Some(max_age) = policy.max_age_ms {
                let cutoff = to_sql_i64(now_ms.saturating_sub(max_age));
                tx.execute(
                    "DELETE FROM tasks WHERE created_at_ms < ?1",
                    params![cutoff],
                )?;
                tx.execute(
                    "DELETE FROM sessions
                     WHERE started_at_ms < ?1
                       AND ended_at_ms IS NOT NULL
                       AND id NOT IN (SELECT DISTINCT session_id FROM tasks)",
                    params![cutoff],
                )?;
            }

            if let Some(max_tasks) = policy.max_tasks {
                tx.execute(
                    "DELETE FROM tasks WHERE id NOT IN (
                         SELECT id FROM tasks ORDER BY created_at_ms DESC, id DESC LIMIT ?1
                     )",
                    params![to_sql_i64(max_tasks as u64)],
                )?;
            }

            if let Some(max_sessions) = policy.max_sessions {
                tx.execute(
                    "DELETE FROM sessions
                     WHERE ended_at_ms IS NOT NULL
                       AND id NOT IN (SELECT DISTINCT session_id FROM tasks)
                       AND id NOT IN (
                         SELECT id FROM sessions ORDER BY started_at_ms DESC, rowid DESC LIMIT ?1
                       )",
                    params![to_sql_i64(max_sessions as u64)],
                )?;
            }

            let sessions_after: i64 =
                tx.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))?;
            let tasks_after: i64 =
                tx.query_row("SELECT COUNT(*) FROM tasks", [], |row| row.get(0))?;
            tx.commit()?;

            Ok(PruneStats {
                deleted_sessions: usize::try_from(sessions_before.saturating_sub(sessions_after))
                    .unwrap_or(0),
                deleted_tasks: usize::try_from(tasks_before.saturating_sub(tasks_after))
                    .unwrap_or(0),
            })
        })
    }

    /// Stores or reinforces a semantic label for a perceptual icon hash (`dHash`) scoped to `process_name`.
    pub fn remember_icon_label(
        &self,
        process_name: &str,
        icon_hash: u64,
        label: &str,
    ) -> Result<(), MemoryError> {
        let proc_clean = process_name.trim().to_ascii_lowercase();
        let label_clean = redact_secrets(label.trim());
        if proc_clean.is_empty() || label_clean.is_empty() {
            return Err(MemoryError::Validation(
                "process_name and label must not be empty".to_string(),
            ));
        }
        let hash_hex = format!("{icon_hash:016x}");
        let ts = to_sql_i64(now_utc_ms());
        retry_busy(|| {
            let conn = self.lock_conn()?;
            conn.execute(
                "INSERT INTO icon_labels (process_name, icon_hash, label, hit_count, updated_at_ms)
                 VALUES (?1, ?2, ?3, 1, ?4)
                 ON CONFLICT(process_name, icon_hash) DO UPDATE SET
                     label = excluded.label,
                     hit_count = icon_labels.hit_count + 1,
                     updated_at_ms = excluded.updated_at_ms",
                params![&proc_clean, &hash_hex, &label_clean, ts],
            )?;
            Ok(())
        })
    }

    /// Loads cached `(icon_dhash, label)` entries for `process_name`, ordered by hit count and recency.
    pub fn lookup_icon_labels(
        &self,
        process_name: &str,
        limit: usize,
    ) -> Result<Vec<(u64, String)>, MemoryError> {
        let proc_clean = process_name.trim().to_ascii_lowercase();
        if proc_clean.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT icon_hash, label
             FROM icon_labels
             WHERE process_name = ?1
             ORDER BY hit_count DESC, updated_at_ms DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![&proc_clean, to_sql_i64(limit as u64)], |row| {
                let hex_str: String = row.get(0)?;
                let label: String = row.get(1)?;
                Ok((hex_str, label))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (hex_str, label) in rows {
            if let Ok(parsed) = u64::from_str_radix(&hex_str, 16) {
                out.push((parsed, label));
            }
        }
        Ok(out)
    }

    /// Verifies SQLite database integrity (`PRAGMA integrity_check`).
    pub fn check_integrity(&self) -> Result<(), MemoryError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare("PRAGMA integrity_check;")?;
        let rows = stmt
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if rows.len() != 1 || !rows[0].eq_ignore_ascii_case("ok") {
            return Err(MemoryError::Validation(format!(
                "SQLite integrity check failed: {}",
                rows.join("; ")
            )));
        }
        Ok(())
    }
}

fn map_session_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionRecord> {
    let started: i64 = row.get(1)?;
    let ended: Option<i64> = row.get(2)?;
    Ok(SessionRecord {
        id: row.get(0)?,
        started_at_ms: from_sql_u64(started),
        ended_at_ms: ended.map(from_sql_u64),
        mode: row.get(3)?,
        metadata_json: row.get(4)?,
    })
}

fn map_task_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRecord> {
    let created: i64 = row.get(5)?;
    let completed: Option<i64> = row.get(6)?;
    let opt_u64 = |idx: usize| -> rusqlite::Result<u64> {
        Ok(row.get::<_, Option<i64>>(idx)?.map_or(0, from_sql_u64))
    };
    let telemetry = TaskTelemetryRecord {
        started_at_ms: Some(from_sql_u64(created)),
        turns_executed: opt_u64(8)? as usize,
        model_name: row.get(9)?,
        prompt_tokens: opt_u64(10)?,
        cached_tokens: opt_u64(11)?,
        completion_tokens: opt_u64(12)?,
        reasoning_tokens: opt_u64(13)?,
        total_llm_ms: opt_u64(14)?,
        total_observe_ms: opt_u64(15)?,
        total_som_ms: opt_u64(16)?,
        total_encode_ms: opt_u64(17)?,
        total_wire_bytes: opt_u64(18)?,
        total_image_bytes: opt_u64(19)?,
    };
    Ok(TaskRecord {
        id: row.get(0)?,
        session_id: row.get(1)?,
        instruction: row.get(2)?,
        summary: row.get(3)?,
        final_state: row.get(4)?,
        created_at_ms: from_sql_u64(created),
        completed_at_ms: completed.map(from_sql_u64),
        error: row.get(7)?,
        telemetry,
    })
}

fn load_workflow_steps(
    conn: &Connection,
    workflow_id: i64,
) -> Result<Vec<WorkflowStepSpec>, MemoryError> {
    let mut stmt = conn.prepare_cached(
        "SELECT step_json, expected_window_title, required_process, required_path
         FROM workflow_steps
         WHERE workflow_id = ?1
         ORDER BY step_order ASC, id ASC",
    )?;
    let raw_rows = stmt
        .query_map(params![workflow_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut steps = Vec::with_capacity(raw_rows.len());
    for (step_json, expected_window_title, required_process, required_path_raw) in raw_rows {
        let step: ActionStep = serde_json::from_str(&step_json)?;
        steps.push(WorkflowStepSpec {
            step,
            expected_window_title,
            required_process,
            required_path: required_path_raw.map(PathBuf::from),
        });
    }
    Ok(steps)
}

/// Validates workflow steps and environment preconditions before replay (`SPEC.md` §12).
#[must_use]
pub fn validate_workflow(
    workflow: &WorkflowRecord,
    ctx: &WorkflowPreconditionContext,
) -> WorkflowValidationReport {
    let mut failures = Vec::new();
    let mut modifying_step_count = 0usize;

    if workflow.steps.is_empty() {
        failures.push(format!("workflow `{}` has no steps", workflow.name));
    }

    for (idx, spec) in workflow.steps.iter().enumerate() {
        if let Err(err) = spec.step.action.validate() {
            failures.push(format!("step {idx} failed domain validation: {err}"));
        }
        if matches!(
            spec.step.action.permission_class(),
            PermissionClass::Modifying | PermissionClass::Consequential
        ) {
            modifying_step_count += 1;
        }
        if let Some(expected_title) = &spec.expected_window_title {
            let trimmed = expected_title.trim();
            if trimmed.is_empty() {
                failures.push(format!(
                    "step {idx}: expected_window_title must not be empty"
                ));
            } else {
                let needle = trimmed.to_lowercase();
                if !ctx
                    .visible_window_titles
                    .iter()
                    .any(|title| title.to_lowercase().contains(&needle))
                {
                    failures.push(format!(
                        "step {idx}: expected window matching `{expected_title}` is not visible"
                    ));
                }
            }
        }
        if let Some(required_proc) = &spec.required_process {
            let trimmed = required_proc.trim();
            if trimmed.is_empty() {
                failures.push(format!("step {idx}: required_process must not be empty"));
            } else {
                let needle = trimmed.to_lowercase();
                if !ctx
                    .running_processes
                    .iter()
                    .any(|proc_name| proc_name.to_lowercase().contains(&needle))
                {
                    failures.push(format!(
                        "step {idx}: required process `{required_proc}` is not running"
                    ));
                }
            }
        }
        if ctx.verify_filesystem_paths {
            if let Some(req_path) = &spec.required_path
                && !req_path.exists()
            {
                failures.push(format!(
                    "step {idx}: required path `{}` does not exist",
                    req_path.display()
                ));
            }
            let target_path = match &spec.step.action {
                ActionKind::FsList { path }
                | ActionKind::FsRead { path }
                | ActionKind::FsDelete { path }
                | ActionKind::FsMove { from: path, .. }
                | ActionKind::FsCopy { from: path, .. }
                | ActionKind::EditFile { path, .. } => Some(path),
                _ => None,
            };
            if let Some(path) = target_path
                && !path.exists()
            {
                failures.push(format!(
                    "step {idx}: target path `{}` does not exist",
                    path.display()
                ));
            }
        }
    }

    WorkflowValidationReport {
        passed: failures.is_empty(),
        failures,
        modifying_step_count,
    }
}
