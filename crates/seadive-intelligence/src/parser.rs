use seadive_core::ActionStep;
use serde::{Deserialize, Serialize};

use crate::error::IntelligenceError;

const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const MAX_SUMMARY_CHARS: usize = 512;
const MAX_DISPLAY_TEXT_CHARS: usize = 200;
const MAX_PLAN_STEPS: usize = 32;
const MIN_STEP_TIMEOUT_MS: u64 = 50;
const MAX_STEP_TIMEOUT_MS: u64 = 120_000;
const DEFAULT_STEP_TIMEOUT_MS: u64 = 5_000;

const fn default_done() -> bool {
    true
}

/// Validated multi-step action plan returned by an intelligence provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPlan {
    pub summary: String,
    pub steps: Vec<ActionStep>,
}

/// Iterative turn plan returned in an observe -> plan -> act -> re-observe loop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnPlan {
    #[serde(default = "default_done")]
    pub done: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<String>,
    #[serde(default)]
    pub needs_vision: bool,
    /// Model-declared hard block: it cannot proceed safely and needs the task to stop.
    #[serde(default, skip_serializing_if = "is_false")]
    pub blocked: bool,
    #[serde(default)]
    pub steps: Vec<ActionStep>,
}

fn normalize_display_text(raw: Option<String>) -> Option<String> {
    let text = raw?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean = if !trimmed
        .bytes()
        .any(|b| b == b'\n' || b == b'\r' || b == b'\t')
        && !trimmed.contains("  ")
    {
        if trimmed.len() == text.len() {
            text
        } else {
            trimmed.to_string()
        }
    } else {
        trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    if clean.chars().count() <= MAX_DISPLAY_TEXT_CHARS {
        return Some(clean);
    }
    let keep = MAX_DISPLAY_TEXT_CHARS.saturating_sub(3);
    let end_byte = clean
        .char_indices()
        .nth(keep)
        .map_or(clean.len(), |(idx, _)| idx);
    let mut out = String::with_capacity(end_byte + 3);
    out.push_str(clean[..end_byte].trim_end());
    out.push_str("...");
    Some(out)
}

const fn is_false(b: &bool) -> bool {
    !*b
}

/// Spoken voice-command transcript extracted from user audio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transcript {
    pub transcript: String,
}

/// Interpretation of the current desktop state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interpretation {
    pub summary: String,
    pub needs_vision: bool,
    #[serde(default)]
    pub target_candidates: Vec<String>,
}

/// Recovery decision proposed after an action failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryPlan {
    pub should_retry: bool,
    pub reason: String,
    #[serde(default)]
    pub replacement_steps: Vec<ActionStep>,
}

fn strip_think_block(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(prefix) = trimmed.get(..7) else {
        return trimmed;
    };
    if !prefix.eq_ignore_ascii_case("<think>") {
        return trimmed;
    }
    const CLOSE_TAG: &[u8; 8] = b"</think>";
    match trimmed.as_bytes()[7..]
        .windows(CLOSE_TAG.len())
        .position(|w| w.eq_ignore_ascii_case(CLOSE_TAG))
    {
        Some(rel_end) => trimmed[7 + rel_end + CLOSE_TAG.len()..].trim(),
        None => trimmed,
    }
}

fn strip_markdown_fences(raw: &str) -> &str {
    let trimmed = strip_think_block(raw);
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let after_lang = rest.find('\n').map_or(rest, |nl| &rest[nl + 1..]);
    let inner = if let Some(close_pos) = after_lang.rfind("\n```") {
        &after_lang[..close_pos]
    } else if let Some(stripped) = after_lang.trim_end().strip_suffix("```") {
        stripped
    } else {
        return trimmed;
    };
    strip_think_block(inner)
}

fn check_raw_bounds(raw: &str) -> Result<&str, IntelligenceError> {
    if raw.len() > MAX_RESPONSE_BYTES.saturating_mul(2) {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!("model response exceeds {MAX_RESPONSE_BYTES} bytes"),
        });
    }
    let trimmed = strip_markdown_fences(raw);
    if trimmed.is_empty() {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: "empty model response".to_string(),
        });
    }
    if trimmed.len() > MAX_RESPONSE_BYTES {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!("model response exceeds {MAX_RESPONSE_BYTES} bytes"),
        });
    }
    Ok(trimmed)
}

fn canonical_action_name(raw: &str) -> String {
    let lowered = raw.trim().to_ascii_lowercase();
    match lowered.as_str() {
        "type" => "type_text".to_string(),
        "press" | "key" | "hotkey" => "press_key".to_string(),
        "click_screen" | "left_click" | "mouse_click" => "click".to_string(),
        "dblclick" | "doubleclick" => "double_click".to_string(),
        "launch" | "launch_application" | "open_app" | "start_app" => "launch_app".to_string(),
        "run" | "exec" | "execute" | "shell" | "command" | "terminal" => "run_process".to_string(),
        "write_file" => "fs_write".to_string(),
        "read_file" => "fs_read".to_string(),
        "list_dir" | "list_files" | "list_directory" => "fs_list".to_string(),
        "delete_file" | "delete" => "fs_delete".to_string(),
        "navigate" | "browse" | "goto" | "open_url" => "browser_navigate".to_string(),
        "extract" | "extract_text" => "browser_extract".to_string(),
        "dom_click" | "web_click" => "browser_click".to_string(),
        "dom_type" | "web_type" => "browser_type".to_string(),
        "set_value" | "fill" => "set_control_value".to_string(),
        "invoke" => "invoke_control".to_string(),
        "select" => "select_control_item".to_string(),
        "focus" => "focus_window".to_string(),
        "annotate" => "annotate_screen".to_string(),
        "draw" | "canvas_draw" => "draw_canvas".to_string(),
        _ => lowered,
    }
}

fn coerce_numeric_string(map: &mut serde_json::Map<String, serde_json::Value>, key: &str) {
    let Some(text) = map.get(key).and_then(serde_json::Value::as_str) else {
        return;
    };
    if let Ok(parsed) = text.trim().parse::<u64>() {
        map.insert(key.to_string(), serde_json::Value::from(parsed));
    }
}

fn normalize_step_object(step: &mut serde_json::Value, index: usize) {
    let Some(map) = step.as_object_mut() else {
        return;
    };
    if let Some(raw_action) = map.get("action").and_then(serde_json::Value::as_str) {
        let canonical = canonical_action_name(raw_action);
        map.insert("action".to_string(), serde_json::Value::from(canonical));
    } else if let Some(action_obj) = map
        .get_mut("action")
        .and_then(serde_json::Value::as_object_mut)
        && let Some(raw_inner) = action_obj.get("action").and_then(serde_json::Value::as_str)
    {
        let canonical = canonical_action_name(raw_inner);
        action_obj.insert("action".to_string(), serde_json::Value::from(canonical));
    }
    if map.get("action").is_some_and(serde_json::Value::is_string) {
        let mut action_map = serde_json::Map::new();
        let keys: Vec<String> = map
            .keys()
            .filter(|k| !matches!(k.as_str(), "id" | "timeout_ms" | "verification"))
            .cloned()
            .collect();
        for key in keys {
            if let Some(val) = map.remove(&key) {
                action_map.insert(key, val);
            }
        }
        map.insert("action".to_string(), serde_json::Value::Object(action_map));
    }
    // Normalize common small-model shorthands inside `action` (keys string, bare `{x,y}` target).
    if let Some(action_obj) = map
        .get_mut("action")
        .and_then(serde_json::Value::as_object_mut)
    {
        if let Some(raw_keys) = action_obj.get("keys").and_then(serde_json::Value::as_str) {
            let split: Vec<serde_json::Value> = raw_keys
                .split('+')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| serde_json::Value::from(s.to_string()))
                .collect();
            action_obj.insert("keys".to_string(), serde_json::Value::Array(split));
        }
        if let Some(t_obj) = action_obj
            .get("target")
            .and_then(serde_json::Value::as_object)
            && !t_obj.contains_key("kind")
            && t_obj.contains_key("x")
            && t_obj.contains_key("y")
            && !t_obj.contains_key("window")
        {
            let x = t_obj.get("x").cloned().unwrap_or(serde_json::Value::Null);
            let y = t_obj.get("y").cloned().unwrap_or(serde_json::Value::Null);
            action_obj.insert(
                "target".to_string(),
                serde_json::json!({ "kind": "screen_point", "value": { "x": x, "y": y } }),
            );
        } else if !action_obj.contains_key("target")
            && matches!(
                action_obj.get("action").and_then(serde_json::Value::as_str),
                Some("click" | "double_click" | "move_mouse" | "type_text")
            )
            && let Some(eid) = action_obj.remove("element_id")
        {
            action_obj.insert(
                "target".to_string(),
                serde_json::json!({ "kind": "element_id", "value": eid }),
            );
        } else if !action_obj.contains_key("target")
            && matches!(
                action_obj.get("action").and_then(serde_json::Value::as_str),
                Some("click" | "double_click" | "move_mouse")
            )
            && action_obj.contains_key("x")
            && action_obj.contains_key("y")
        {
            if let (Some(x), Some(y)) = (action_obj.remove("x"), action_obj.remove("y")) {
                action_obj.insert(
                    "target".to_string(),
                    serde_json::json!({ "kind": "screen_point", "value": { "x": x, "y": y } }),
                );
            }
        }
    }
    coerce_numeric_string(map, "id");
    coerce_numeric_string(map, "timeout_ms");
    if map.get("id").is_none_or(serde_json::Value::is_null) {
        map.insert("id".to_string(), serde_json::Value::from(index as u64 + 1));
    }
    if map.get("timeout_ms").is_none_or(serde_json::Value::is_null) {
        map.insert(
            "timeout_ms".to_string(),
            serde_json::Value::from(DEFAULT_STEP_TIMEOUT_MS),
        );
    }
    match map.get("verification") {
        None | Some(serde_json::Value::Null) => {
            map.insert(
                "verification".to_string(),
                serde_json::json!({ "type": "none" }),
            );
        }
        Some(serde_json::Value::String(raw)) => {
            let tag = raw.trim().to_ascii_lowercase();
            map.insert(
                "verification".to_string(),
                serde_json::json!({ "type": tag }),
            );
        }
        Some(_) => {}
    }
}

fn parse_normalized_steps_json<T: serde::de::DeserializeOwned>(
    trimmed: &str,
    steps_key: &str,
    err_label: &str,
) -> Result<T, IntelligenceError> {
    // Fast path: strict `json_schema` / canonical outputs deserialize directly into `T`
    // in a single streaming pass with zero intermediate `serde_json::Value` AST allocations.
    if let Ok(direct) = serde_json::from_str::<T>(trimmed) {
        return Ok(direct);
    }

    let mut val: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| IntelligenceError::InvalidModelResponse {
            reason: format!("malformed {err_label} JSON: {e}"),
        })?;
    if let Some(steps) = val
        .as_object_mut()
        .and_then(|obj| obj.get_mut(steps_key))
        .and_then(serde_json::Value::as_array_mut)
    {
        for (idx, step) in steps.iter_mut().enumerate() {
            normalize_step_object(step, idx);
        }
    }
    serde_json::from_value(val).map_err(|e| IntelligenceError::InvalidModelResponse {
        reason: format!("malformed {err_label} JSON: {e}"),
    })
}

fn validate_steps(steps: &[ActionStep], allow_empty: bool) -> Result<(), IntelligenceError> {
    if !allow_empty && steps.is_empty() {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: "plan must contain at least 1 action step".to_string(),
        });
    }
    if steps.len() > MAX_PLAN_STEPS {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!(
                "plan step count {} exceeds max {MAX_PLAN_STEPS}",
                steps.len()
            ),
        });
    }
    for step in steps {
        if !(MIN_STEP_TIMEOUT_MS..=MAX_STEP_TIMEOUT_MS).contains(&step.timeout_ms) {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: format!(
                    "step {} timeout_ms {} outside {MIN_STEP_TIMEOUT_MS}..={MAX_STEP_TIMEOUT_MS}",
                    step.id, step.timeout_ms
                ),
            });
        }
        step.action
            .validate()
            .map_err(|e| IntelligenceError::InvalidModelResponse {
                reason: format!("step {} failed action validation: {e}", step.id),
            })?;
        step.verification
            .validate()
            .map_err(|e| IntelligenceError::InvalidModelResponse {
                reason: format!("step {} failed verification validation: {e}", step.id),
            })?;
    }
    Ok(())
}

/// Parses and strictly validates an untrusted JSON [`AgentPlan`] before orchestration.
pub fn parse_and_validate_plan(raw_json: &str) -> Result<AgentPlan, IntelligenceError> {
    let trimmed = check_raw_bounds(raw_json)?;
    let plan: AgentPlan = parse_normalized_steps_json(trimmed, "steps", "plan")?;

    if plan.summary.trim().is_empty() || plan.summary.chars().count() > MAX_SUMMARY_CHARS {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!("plan summary must be 1..={MAX_SUMMARY_CHARS} chars"),
        });
    }
    validate_steps(&plan.steps, false)?;
    Ok(plan)
}

/// Parses and validates an untrusted JSON [`Interpretation`].
pub fn parse_and_validate_interpretation(
    raw_json: &str,
) -> Result<Interpretation, IntelligenceError> {
    let trimmed = check_raw_bounds(raw_json)?;
    let interp: Interpretation =
        serde_json::from_str(trimmed).map_err(|e| IntelligenceError::InvalidModelResponse {
            reason: format!("malformed interpretation JSON: {e}"),
        })?;
    if interp.summary.trim().is_empty() || interp.summary.chars().count() > MAX_SUMMARY_CHARS {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!("interpretation summary must be 1..={MAX_SUMMARY_CHARS} chars"),
        });
    }
    if interp.target_candidates.len() > MAX_PLAN_STEPS {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: "too many target candidates".to_string(),
        });
    }
    Ok(interp)
}

/// Parses and validates an untrusted JSON [`RecoveryPlan`].
pub fn parse_and_validate_recovery(raw_json: &str) -> Result<RecoveryPlan, IntelligenceError> {
    let trimmed = check_raw_bounds(raw_json)?;
    let recovery: RecoveryPlan =
        parse_normalized_steps_json(trimmed, "replacement_steps", "recovery")?;
    if recovery.reason.trim().is_empty() || recovery.reason.chars().count() > MAX_SUMMARY_CHARS {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!("recovery reason must be 1..={MAX_SUMMARY_CHARS} chars"),
        });
    }
    validate_steps(&recovery.replacement_steps, true)?;
    Ok(recovery)
}

/// Parses and strictly validates an untrusted JSON [`TurnPlan`].
pub fn parse_and_validate_turn_plan(raw_json: &str) -> Result<TurnPlan, IntelligenceError> {
    let trimmed = check_raw_bounds(raw_json)?;
    let turn: TurnPlan = parse_normalized_steps_json(trimmed, "steps", "turn plan")?;
    if turn.summary.trim().is_empty() || turn.summary.chars().count() > MAX_SUMMARY_CHARS {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: format!("turn plan summary must be 1..={MAX_SUMMARY_CHARS} chars"),
        });
    }
    let mut turn = turn;
    turn.display_text = normalize_display_text(turn.display_text);
    if let Some(q) = &turn.question {
        let trimmed_q = q.trim();
        if trimmed_q.is_empty() {
            turn.question = None;
        } else if trimmed_q.chars().count() > 280 {
            return Err(IntelligenceError::InvalidModelResponse {
                reason: "turn plan question must be 1..=280 chars".to_string(),
            });
        }
    }
    let allow_empty = turn.done || turn.question.is_some() || turn.needs_vision || turn.blocked;
    validate_steps(&turn.steps, allow_empty)?;
    Ok(turn)
}

/// Parses and validates an untrusted JSON [`Transcript`].
pub fn parse_and_validate_transcript(raw_json: &str) -> Result<String, IntelligenceError> {
    let trimmed = check_raw_bounds(raw_json)?;
    let parsed: Transcript =
        serde_json::from_str(trimmed).map_err(|e| IntelligenceError::InvalidModelResponse {
            reason: format!("malformed transcript JSON: {e}"),
        })?;
    let clean = parsed.transcript.trim();
    if clean.is_empty() {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: "no speech detected (empty transcript)".to_string(),
        });
    }
    if clean.chars().count() > 2048 {
        return Err(IntelligenceError::InvalidModelResponse {
            reason: "transcript exceeds 2048 chars".to_string(),
        });
    }
    Ok(clean.to_string())
}
