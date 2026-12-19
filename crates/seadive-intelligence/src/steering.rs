//! Zero-LLM deterministic fast-path router for mid-flight steering prompts (`#![forbid(unsafe_code)]`).

const NUDGE_STEP_PX: i32 = 32;

/// Parsed intent of a mid-flight steering voice/text input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteeringCommand {
    /// Cancel/abort execution immediately (`0` cloud tokens).
    Abort,
    /// Hold execution paused until resumed or steered (`0` cloud tokens).
    Pause,
    /// Resume paused execution without new plan modifications (`0` cloud tokens).
    Resume,
    /// Nudge cursor relative to current position (`0` cloud tokens).
    NudgeCursor { dx: i32, dy: i32 },
    /// Click at the current cursor location (`0` cloud tokens).
    ClickHere,
    /// Context-aware continuation instruction routed to the live orchestrator planner.
    ContextSteer(String),
}

fn strip_filler_prefix<'a>(words: &'a [&'a str]) -> &'a [&'a str] {
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        let is_prefix = matches!(w, "please" | "hey" | "ok" | "okay" | "um" | "uh" | "just")
            || (w == "wait" && i + 1 < words.len() && words[i + 1] != "a" && words[i + 1] != "for");
        if is_prefix && i + 1 < words.len() {
            i += 1;
        } else {
            break;
        }
    }
    &words[i..]
}

fn strip_filler_suffix<'a>(words: &'a [&'a str]) -> &'a [&'a str] {
    let mut end = words.len();
    while end > 0 {
        if end >= 3
            && matches!(
                words[end - 3..end],
                ["for", "a", "second" | "minute" | "moment" | "bit"]
            )
            || end >= 2
                && matches!(
                    words[end - 2..end],
                    ["right", "now"]
                        | ["the", "task"]
                        | ["doing", "that"]
                        | ["a", "second" | "minute" | "moment" | "bit"]
                )
        {
            end -= if end >= 3 && words[end - 3] == "for" {
                3
            } else {
                2
            };
            continue;
        }
        if matches!(
            words[end - 1],
            "please" | "now" | "it" | "that" | "this" | "everything"
        ) && end > 1
        {
            end -= 1;
        } else {
            break;
        }
    }
    &words[..end]
}

/// Classifies `raw` into a zero-LLM local fast-path action or full `ContextSteer` prompt.
#[must_use]
pub fn parse_steering_command(raw: &str) -> SteeringCommand {
    let trimmed = raw.trim();
    let normalized = trimmed
        .trim_end_matches(['.', '!', '?', ','])
        .trim()
        .to_ascii_lowercase();

    match normalized.as_str() {
        "stop" | "cancel" | "abort" | "stop it" | "stop now" | "halt" => {
            return SteeringCommand::Abort;
        }
        "pause" | "wait" | "hold on" | "wait a second" | "hold" | "freeze" => {
            return SteeringCommand::Pause;
        }
        "resume" | "continue" | "go on" | "proceed" | "keep going" | "go ahead" => {
            return SteeringCommand::Resume;
        }
        "left" | "a bit left" | "move left" | "nudge left" => {
            return SteeringCommand::NudgeCursor {
                dx: -NUDGE_STEP_PX,
                dy: 0,
            };
        }
        "right" | "a bit right" | "move right" | "nudge right" => {
            return SteeringCommand::NudgeCursor {
                dx: NUDGE_STEP_PX,
                dy: 0,
            };
        }
        "up" | "a bit up" | "move up" | "nudge up" => {
            return SteeringCommand::NudgeCursor {
                dx: 0,
                dy: -NUDGE_STEP_PX,
            };
        }
        "down" | "a bit down" | "move down" | "nudge down" => {
            return SteeringCommand::NudgeCursor {
                dx: 0,
                dy: NUDGE_STEP_PX,
            };
        }
        "click" | "click here" | "click now" | "tap" => return SteeringCommand::ClickHere,
        _ => {}
    }

    let words: Vec<&str> = normalized
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let core = strip_filler_suffix(strip_filler_prefix(&words));
    if !core.is_empty() && core.len() <= 3 {
        if core
            .iter()
            .all(|w| matches!(*w, "stop" | "cancel" | "abort" | "halt"))
        {
            return SteeringCommand::Abort;
        }
        if core
            .iter()
            .all(|w| matches!(*w, "pause" | "wait" | "hold" | "freeze"))
            || core == ["hold", "on"]
        {
            return SteeringCommand::Pause;
        }
        if core
            .iter()
            .all(|w| matches!(*w, "resume" | "continue" | "proceed"))
            || matches!(core, ["go", "on"] | ["keep", "going"] | ["go", "ahead"])
        {
            return SteeringCommand::Resume;
        }
    }

    SteeringCommand::ContextSteer(trimmed.to_string())
}
