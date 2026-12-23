#![forbid(unsafe_code)]
//! Safety authorization, approval binding, secret redaction, and audit records for Seadive.

use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use seadive_core::{ActionId, ActionKind, ActionStep, CoreError, PermissionClass, TaskId};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Execution approval policy controlling when modifying or consequential steps require user confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalMode {
    /// Default: prompt for confirmation on all modifying and consequential actions.
    #[default]
    Confirm,
    /// Auto-approve UI and browser steps; prompt only for system/file actions (`FsWrite`, `FsDelete`, `RunProcess`).
    AutoUi,
    /// Execute all validated steps automatically without prompts while keeping safety validation and bounds active.
    FullAuto,
    /// Interactive "Show / Guide Me" mode: draws click-through screen instructions instead of sending UI inputs.
    Guide,
}

impl ApprovalMode {
    /// Returns the canonical lowercase CLI/config name for this mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::AutoUi => "auto-ui",
            Self::FullAuto => "full-auto",
            Self::Guide => "guide",
        }
    }

    /// Returns a concise display label for the interactive HUD.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Confirm => "Confirm (Y/N)",
            Self::AutoUi => "Auto-UI (Safe Sys)",
            Self::FullAuto => "Full-Auto",
            Self::Guide => "Guide (Show Me)",
        }
    }

    /// Cycles to the next execution mode (`Confirm -> AutoUi -> FullAuto -> Guide -> Confirm`).
    #[must_use]
    pub const fn cycle(self) -> Self {
        match self {
            Self::Confirm => Self::AutoUi,
            Self::AutoUi => Self::FullAuto,
            Self::FullAuto => Self::Guide,
            Self::Guide => Self::Confirm,
        }
    }

    /// Returns `true` when `action` requires interactive `[Y/N]` confirmation under this mode.
    #[must_use]
    pub fn requires_confirmation(self, action: &ActionKind) -> bool {
        match action.permission_class() {
            PermissionClass::Read | PermissionClass::Reversible => false,
            PermissionClass::Modifying | PermissionClass::Consequential => match self {
                Self::Confirm | Self::Guide => true,
                Self::AutoUi => matches!(
                    action,
                    ActionKind::FsWrite { .. }
                        | ActionKind::FsMove { .. }
                        | ActionKind::FsCopy { .. }
                        | ActionKind::FsDelete { .. }
                        | ActionKind::EditFile { .. }
                        | ActionKind::RunProcess { .. }
                ),
                Self::FullAuto => false,
            },
        }
    }
}

impl fmt::Display for ApprovalMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ApprovalMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "confirm" => Ok(Self::Confirm),
            "auto-ui" | "autoui" | "auto_ui" => Ok(Self::AutoUi),
            "full-auto" | "fullauto" | "full_auto" => Ok(Self::FullAuto),
            "guide" | "show-me" | "show_me" => Ok(Self::Guide),
            other => Err(format!(
                "expected one of `confirm`, `auto-ui`, `full-auto`, `guide`, got `{other}`"
            )),
        }
    }
}

/// Decision returned by an [`ApprovalHandler`] for modifying or consequential actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approve,
    Deny { reason: String },
}

/// Interactive or policy callback approving bound action fingerprints.
pub trait ApprovalHandler: Send + Sync {
    fn decide(&self, step: &ActionStep, fingerprint: &str) -> ApprovalDecision;

    /// Cancellable approval hook; defaults to [`Self::decide`].
    fn decide_cancellable(
        &self,
        step: &ActionStep,
        fingerprint: &str,
        _cancel: &seadive_runtime::CancelToken,
    ) -> ApprovalDecision {
        self.decide(step, fingerprint)
    }
}

/// Wraps an interactive [`ApprovalHandler`] with a runtime [`ApprovalMode`] policy.
#[derive(Debug, Clone)]
pub struct PolicyApprovalHandler<H> {
    mode: ApprovalMode,
    inner: H,
}

impl<H> PolicyApprovalHandler<H> {
    /// Creates a policy-enforcing approval wrapper around `inner`.
    #[must_use]
    pub const fn new(mode: ApprovalMode, inner: H) -> Self {
        Self { mode, inner }
    }

    /// Returns the configured [`ApprovalMode`].
    #[must_use]
    pub const fn mode(&self) -> ApprovalMode {
        self.mode
    }
}

impl<H: ApprovalHandler> ApprovalHandler for PolicyApprovalHandler<H> {
    fn decide(&self, step: &ActionStep, fingerprint: &str) -> ApprovalDecision {
        if !self.mode.requires_confirmation(&step.action) {
            return ApprovalDecision::Approve;
        }
        self.inner.decide(step, fingerprint)
    }
}

/// Errors returned by safety validation and authorization.
#[derive(Debug, Error)]
pub enum SafetyError {
    /// Action failed schema/argument validation.
    #[error("action validation failed: {0}")]
    Validation(#[from] CoreError),

    /// Action requires explicit approval bound to its fingerprint.
    #[error("approval required for {class} action {action_id} ({fingerprint})")]
    ApprovalRequired {
        action_id: ActionId,
        class: PermissionClass,
        fingerprint: String,
    },

    /// Action could not be serialized deterministically for approval binding.
    #[error("failed to fingerprint action {action_id}: {reason}")]
    FingerprintFailed { action_id: ActionId, reason: String },

    /// Approval handler denied the action.
    #[error("action {action_id} denied: {reason}")]
    Denied { action_id: ActionId, reason: String },
}

/// Immutable audit record emitted for every authorized/executed action (`SPEC.md` §11.3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub task_id: TaskId,
    pub action_id: ActionId,
    pub category: PermissionClass,
    pub target: String,
    pub fingerprint: String,
    pub authorization_result: String,
    pub timestamp_ms: u64,
    pub outcome: String,
    pub verified: bool,
}

impl AuditEntry {
    /// Builds an audit entry with current UTC Unix milliseconds and redacted target/outcome strings.
    #[must_use]
    pub fn record(
        task_id: TaskId,
        step: &ActionStep,
        authorization_result: impl Into<String>,
        outcome: impl Into<String>,
        verified: bool,
    ) -> Self {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            task_id,
            action_id: step.id,
            category: step.action.permission_class(),
            target: redact_secrets(&step.action.target_summary()),
            fingerprint: SafetyEngine::fingerprint(step)
                .unwrap_or_else(|_| "unserializable".to_string()),
            authorization_result: redact_secrets(&authorization_result.into()),
            timestamp_ms,
            outcome: redact_secrets(&outcome.into()),
            verified,
        }
    }
}

/// Independent safety authorization engine enforcing `SPEC.md` §11 rules.
#[derive(Debug, Default, Clone)]
pub struct SafetyEngine;

impl SafetyEngine {
    /// Creates a new safety engine.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Computes a deterministic BLAKE3 fingerprint bound to the exact action, timeout, and verification.
    pub fn fingerprint(step: &ActionStep) -> Result<String, SafetyError> {
        let mut hasher = blake3::Hasher::new();
        serde_json::to_writer(&mut hasher, step).map_err(|err| SafetyError::FingerprintFailed {
            action_id: step.id,
            reason: err.to_string(),
        })?;
        Ok(hasher.finalize().to_hex().to_string())
    }

    /// Validates `step` and enforces permission-class authorization independently of the planner.
    pub fn authorize(
        &self,
        step: &ActionStep,
        approver: Option<&dyn ApprovalHandler>,
    ) -> Result<String, SafetyError> {
        self.authorize_cancellable(step, approver, None)
    }

    /// Validates `step` and enforces permission-class authorization while honoring `cancel`.
    pub fn authorize_cancellable(
        &self,
        step: &ActionStep,
        approver: Option<&dyn ApprovalHandler>,
        cancel: Option<&seadive_runtime::CancelToken>,
    ) -> Result<String, SafetyError> {
        step.action.validate()?;

        let class = step.action.permission_class();
        let fingerprint = Self::fingerprint(step)?;

        match class {
            PermissionClass::Read | PermissionClass::Reversible => Ok(fingerprint),
            PermissionClass::Modifying | PermissionClass::Consequential => {
                let Some(handler) = approver else {
                    return Err(SafetyError::ApprovalRequired {
                        action_id: step.id,
                        class,
                        fingerprint,
                    });
                };

                let decision = match cancel {
                    Some(token) => handler.decide_cancellable(step, &fingerprint, token),
                    None => handler.decide(step, &fingerprint),
                };
                match decision {
                    ApprovalDecision::Approve => Ok(fingerprint),
                    ApprovalDecision::Deny { reason } => Err(SafetyError::Denied {
                        action_id: step.id,
                        reason,
                    }),
                }
            }
        }
    }
}

/// Zero-copy fast check + redaction of common secret patterns returning `Cow::Borrowed`
/// without allocating whenever the input contains no secret prefixes.
#[must_use]
pub fn redact_secrets_cow(input: &str) -> Cow<'_, str> {
    let bytes = input.as_bytes();
    if !may_contain_secret_marker(bytes) {
        return Cow::Borrowed(input);
    }

    let mut out: Option<String> = None;
    let mut clean_start = 0usize;
    let mut idx = 0usize;

    while idx < bytes.len() {
        let rest = &bytes[idx..];
        let at_word_boundary = idx == 0 || !is_word_byte(bytes[idx - 1]);
        if at_word_boundary
            && rest.len() >= 7
            && rest[..6].eq_ignore_ascii_case(b"bearer")
            && matches!(rest[6], b' ' | b'\t')
        {
            let mut prefix_len = 6;
            while prefix_len < rest.len() && matches!(rest[prefix_len], b' ' | b'\t') {
                prefix_len += 1;
            }
            let val_start = idx + prefix_len;
            let (keep_end, next_idx) = scan_secret_value(bytes, val_start);
            let dst = out.get_or_insert_with(|| String::with_capacity(input.len()));
            dst.push_str(&input[clean_start..idx]);
            dst.push_str(&input[idx..keep_end]);
            dst.push_str("[REDACTED]");
            idx = next_idx;
            clean_start = idx;
            continue;
        }

        if at_word_boundary
            && rest.len() >= 11
            && rest[..3].eq_ignore_ascii_case(b"sk-")
            && rest[3..11]
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            let dst = out.get_or_insert_with(|| String::with_capacity(input.len()));
            dst.push_str(&input[clean_start..idx]);
            dst.push_str("[REDACTED]");
            idx += 3;
            while idx < bytes.len()
                && (bytes[idx].is_ascii_alphanumeric() || bytes[idx] == b'-' || bytes[idx] == b'_')
            {
                idx += 1;
            }
            clean_start = idx;
            continue;
        }

        let at_key_boundary = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        if at_key_boundary && let Some(prefix_len) = match_secret_assignment_bytes(rest) {
            let val_start = idx + prefix_len;
            let (keep_end, next_idx) = scan_secret_value(bytes, val_start);
            let dst = out.get_or_insert_with(|| String::with_capacity(input.len()));
            dst.push_str(&input[clean_start..idx]);
            dst.push_str(&input[idx..keep_end]);
            dst.push_str("[REDACTED]");
            idx = next_idx;
            clean_start = idx;
            continue;
        }

        let ch_len = utf8_char_width(bytes[idx]);
        idx = (idx + ch_len).min(bytes.len());
    }

    match out {
        None => Cow::Borrowed(input),
        Some(mut dst) => {
            if clean_start < input.len() {
                dst.push_str(&input[clean_start..]);
            }
            Cow::Owned(dst)
        }
    }
}

/// Redacts common secret patterns (`Bearer ...`, `sk-...`, `api_key=...`, `token=...`, etc.)
/// before storing audit records or sending text externally.
#[must_use]
pub fn redact_secrets(input: &str) -> String {
    redact_secrets_cow(input).into_owned()
}

#[inline]
const fn utf8_char_width(first_byte: u8) -> usize {
    match first_byte {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

#[inline]
const fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Scans a secret value starting at `val_start`, preserving surrounding quotes and JSON delimiters.
/// Returns `(keep_prefix_end, resume_after_secret_idx)`.
fn scan_secret_value(bytes: &[u8], val_start: usize) -> (usize, usize) {
    if val_start + 1 < bytes.len() && bytes[val_start] == b'\\' && bytes[val_start + 1] == b'"' {
        let mut i = val_start + 2;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                return (val_start + 2, i);
            }
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            i += 1;
        }
        return (val_start + 2, bytes.len());
    }
    if val_start < bytes.len() && (bytes[val_start] == b'"' || bytes[val_start] == b'\'') {
        let quote = bytes[val_start];
        let mut i = val_start + 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if bytes[i] == quote {
                return (val_start + 1, i);
            }
            i += 1;
        }
        return (val_start + 1, bytes.len());
    }
    let mut i = val_start;
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && !matches!(bytes[i], b',' | b'"' | b'\'' | b'}' | b']' | b';' | b'&')
    {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            break;
        }
        i += 1;
    }
    (val_start, i)
}

#[inline]
fn may_contain_secret_marker(bytes: &[u8]) -> bool {
    if bytes.len() < 6 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b's' | b'S' if i + 2 < bytes.len() => {
                let n1 = bytes[i + 1];
                if (n1 == b'k' || n1 == b'K') && bytes[i + 2] == b'-' {
                    return true;
                }
                if (n1 == b'e' || n1 == b'E')
                    && i + 6 <= bytes.len()
                    && bytes[i..i + 6].eq_ignore_ascii_case(b"secret")
                {
                    return true;
                }
            }
            b'b' | b'B'
                if i + 7 <= bytes.len()
                    && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
                    && matches!(bytes[i + 6], b' ' | b'\t') =>
            {
                return true;
            }
            b'a' | b'A'
                if i + 6 <= bytes.len() && bytes[i..i + 6].eq_ignore_ascii_case(b"apikey") =>
            {
                return true;
            }
            b'a' | b'A'
                if i + 7 <= bytes.len() && bytes[i..i + 7].eq_ignore_ascii_case(b"api_key") =>
            {
                return true;
            }
            b't' | b'T'
                if i + 5 <= bytes.len() && bytes[i..i + 5].eq_ignore_ascii_case(b"token") =>
            {
                return true;
            }
            b'p' | b'P'
                if (i + 6 <= bytes.len() && bytes[i..i + 6].eq_ignore_ascii_case(b"passwd"))
                    || (i + 8 <= bytes.len()
                        && bytes[i..i + 8].eq_ignore_ascii_case(b"password"))
                    || (i + 11 <= bytes.len()
                        && bytes[i..i + 11].eq_ignore_ascii_case(b"private_key")) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn match_secret_assignment_bytes(rest: &[u8]) -> Option<usize> {
    const KEYS: &[&[u8]] = &[
        b"private_key",
        b"secret_key",
        b"api_key",
        b"apikey",
        b"password",
        b"passwd",
        b"secret",
        b"token",
    ];
    for key in KEYS {
        if rest.len() > key.len() && rest[..key.len()].eq_ignore_ascii_case(key) {
            let mut offset = key.len();
            if offset + 1 < rest.len() && rest[offset] == b'\\' && rest[offset + 1] == b'"' {
                offset += 2;
            } else if offset < rest.len() && rest[offset] == b'"' {
                offset += 1;
            }
            while offset < rest.len() && matches!(rest[offset], b' ' | b'\t') {
                offset += 1;
            }
            if offset < rest.len() && (rest[offset] == b'=' || rest[offset] == b':') {
                offset += 1;
                while offset < rest.len() && matches!(rest[offset], b' ' | b'\t') {
                    offset += 1;
                }
                return Some(offset);
            }
        }
    }
    None
}
