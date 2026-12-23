use std::collections::HashMap;
use std::io::{Cursor, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use seadive_core::{CapturedFrame, Rect, ScreenPoint, WindowId, WindowInfo};
use seadive_perception::DesktopObservation;
use seadive_safety::redact_secrets_cow;
use serde::{Deserialize, Serialize};

use crate::error::IntelligenceError;
use crate::preprocess::{PromptPreprocessResult, score_element_with_instruction_tokens};
use crate::som::UiSection;

const MAX_INSTRUCTION_CHARS: usize = 2_048;
const MAX_WINDOW_TITLE_CHARS: usize = 180;
const MAX_ELEMENT_NAME_CHARS: usize = 160;
const MAX_AUTOMATION_ID_CHARS: usize = 96;
const MAX_BROWSER_URL_CHARS: usize = 512;
const MAX_BROWSER_TEXT_CHARS: usize = 160;
const MAX_RECENT_RESULT_CHARS: usize = 1_200;

const fn is_false(b: &bool) -> bool {
    !*b
}

const fn is_true(b: &bool) -> bool {
    *b
}

const fn default_true() -> bool {
    true
}

fn cap_chars(text: &str, max_chars: usize) -> String {
    // Byte length is an upper bound on UTF-8 char count: skip full char scan when short.
    if text.len() <= max_chars || text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = text.chars().take(keep).collect();
    out.push_str("...");
    out
}

fn redacted_capped(text: &str, max_chars: usize) -> String {
    let redacted = redact_secrets_cow(text);
    cap_chars(&redacted, max_chars)
}

/// Compact active/target or open window descriptor transmitted to a reasoning provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactWindow {
    pub id: WindowId,
    pub title: String,
    pub process_name: Option<String>,
    pub rect: Rect,
    pub dpi: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_minimized: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_foreground: bool,
}

fn to_compact_window(w: &WindowInfo) -> CompactWindow {
    CompactWindow {
        id: w.id,
        title: redacted_capped(&w.title, MAX_WINDOW_TITLE_CHARS),
        process_name: w.process_name.as_deref().map(|p| cap_chars(p, 64)),
        rect: w.rect,
        dpi: w.dpi,
        is_minimized: w.is_minimized,
        is_foreground: w.is_foreground,
    }
}

/// Compact UI element descriptor minimizing token footprint.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CompactElement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<usize>,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub automation_id: String,
    pub control_type: i32,
    pub control_type_name: String,
    pub rect: Rect,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub is_enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_focus: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_state: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_selected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expand_collapse_state: Option<i32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help_text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accelerator_key: String,
}

/// Compact interactive DOM element descriptor from an active CDP browser tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactBrowserElement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<usize>,
    pub selector: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub input_type: String,
}

/// Compact active browser tab context attached when a local CDP port is reachable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactBrowserContext {
    pub port: u16,
    pub target_id: String,
    pub title: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_state: Option<String>,
    pub elements: Vec<CompactBrowserElement>,
}

/// Visual grounding mark fusing UIA, Windows OCR, or icon detection for Set-of-Marks (SoM).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactSomMark {
    pub id: usize,
    pub source: String,
    pub label: String,
    pub rect: Rect,
    pub center: ScreenPoint,
}

/// Pre-encoded image bytes ready for vision API upload (e.g. native WinRT JPEG).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedFrameImage {
    pub mime_type: &'static str,
    pub bytes: Vec<u8>,
}

/// Task-specific, redacted context sent to [`crate::IntelligenceProvider`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompactContext {
    // Prefix-cache discipline: task-invariant fields sit first; volatile state sits last.
    pub instruction: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_window: Option<CompactWindow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<CompactWindow>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_diff: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<CompactElement>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub som_marks: Vec<CompactSomMark>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<UiSection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser: Option<CompactBrowserContext>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preprocess: Option<PromptPreprocessResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed_element_ids: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent_results: Vec<String>,
    #[serde(skip_serializing)]
    pub screenshot: Option<CapturedFrame>,
    #[serde(skip_serializing)]
    pub encoded_image: Option<EncodedFrameImage>,
    /// When `false` (default), providers send vision frames at `detail="low"` / `MEDIA_RESOLUTION_LOW`.
    #[serde(default, skip_serializing)]
    pub high_detail_vision: bool,
    /// Optional append-only frozen baseline + prior diff turns for KV prefix-cache reuse.
    #[serde(default, skip_serializing)]
    pub prior_turn_messages: Vec<String>,
    /// Hint consumed only when `ThinkingMode::Auto` is active (never overrides fixed modes).
    #[serde(default, skip_serializing)]
    pub escalate_thinking: bool,
}

impl CompactContext {
    /// Attaches compact redacted browser DOM metadata to the context.
    #[must_use]
    pub fn with_browser(mut self, mut browser: CompactBrowserContext) -> Self {
        browser.title = redacted_capped(&browser.title, MAX_WINDOW_TITLE_CHARS);
        browser.url = redacted_capped(&browser.url, MAX_BROWSER_URL_CHARS);
        browser.page_state = browser
            .page_state
            .map(|s| redacted_capped(&s, MAX_BROWSER_TEXT_CHARS * 2));
        for el in &mut browser.elements {
            el.selector = cap_chars(&el.selector, MAX_ELEMENT_NAME_CHARS);
            el.tag = cap_chars(&el.tag, 24);
            el.role = cap_chars(&el.role, 32);
            el.input_type = cap_chars(&el.input_type, 24);
            el.label = redacted_capped(&el.label, MAX_BROWSER_TEXT_CHARS);
            el.text = redacted_capped(&el.text, MAX_BROWSER_TEXT_CHARS);
        }
        self.browser = Some(browser);
        self
    }

    /// Attaches Set-of-Marks visual grounding entries cleanly redacted before serialization.
    #[must_use]
    pub fn with_som_marks(mut self, mut marks: Vec<CompactSomMark>) -> Self {
        for mark in &mut marks {
            mark.label = redacted_capped(&mark.label, MAX_ELEMENT_NAME_CHARS);
        }
        self.som_marks = marks;
        self
    }

    /// Attaches local NLP prompt preprocessing metadata and constraints (redacting any copied secrets).
    #[must_use]
    pub fn with_preprocess(mut self, mut preprocess: PromptPreprocessResult) -> Self {
        for clause in &mut preprocess.clauses {
            *clause = redacted_capped(clause, MAX_ELEMENT_NAME_CHARS);
        }
        for lit in &mut preprocess.quoted_literals {
            *lit = redacted_capped(lit, MAX_ELEMENT_NAME_CHARS);
        }
        for phrase in &mut preprocess.target_phrases {
            *phrase = redacted_capped(phrase, MAX_ELEMENT_NAME_CHARS);
        }
        if let Some(app) = preprocess.app_intent.as_mut() {
            app.app_query = redacted_capped(&app.app_query, MAX_ELEMENT_NAME_CHARS);
        }
        if let Some(br) = preprocess.browser_intent.as_mut()
            && let Some(url) = br.url_hint.as_mut()
        {
            *url = redacted_capped(url, MAX_BROWSER_URL_CHARS);
        }
        self.preprocess = Some(preprocess);
        self
    }
}

/// Constructs a compact, secret-redacted context scoped strictly to the target observation.
#[must_use]
pub fn build_compact_context(
    instruction: &str,
    obs: &DesktopObservation,
    recent_results: &[String],
    max_elements: usize,
    screenshot: Option<CapturedFrame>,
) -> CompactContext {
    build_compact_context_with_targets(
        instruction,
        &[],
        obs,
        recent_results,
        max_elements,
        screenshot,
    )
}

/// Constructs a compact context using precomputed [`crate::PromptAnalysis::target_phrases`]
/// so the most relevant UIA elements rank into the top budget slots on Turn 1.
#[must_use]
pub fn build_compact_context_with_analysis(
    instruction: &str,
    analysis: &crate::preprocess::PromptAnalysis,
    obs: &DesktopObservation,
    recent_results: &[String],
    max_elements: usize,
    screenshot: Option<CapturedFrame>,
) -> CompactContext {
    build_compact_context_with_targets(
        instruction,
        &analysis.target_phrases,
        obs,
        recent_results,
        max_elements,
        screenshot,
    )
}

fn build_compact_context_with_targets(
    instruction: &str,
    target_phrases: &[String],
    obs: &DesktopObservation,
    recent_results: &[String],
    max_elements: usize,
    screenshot: Option<CapturedFrame>,
) -> CompactContext {
    let win_ref = obs.target_window.as_ref().or(obs.active_window.as_ref());
    let active_window = win_ref.map(to_compact_window);
    let mut windows: Vec<CompactWindow> =
        obs.windows.iter().take(20).map(to_compact_window).collect();
    if let Some(fg) = active_window.as_ref()
        && !windows.iter().any(|w| w.id == fg.id)
        && obs.windows.iter().skip(20).any(|w| w.id == fg.id)
    {
        if windows.len() >= 20 {
            windows.pop();
        }
        windows.push(fg.clone());
    }

    let classify_tier = |n: &seadive_core::UiTreeNode| -> u8 {
        if !n.element.bounding_rect.is_valid() || !n.element.is_enabled || n.element.is_offscreen {
            return 3;
        }
        let ct = n.element.control_type_name.to_ascii_lowercase();
        let name_l = n.element.name.to_ascii_lowercase();
        let is_high_signal_control = matches!(
            ct.as_str(),
            "button"
                | "radiobutton"
                | "checkbox"
                | "edit"
                | "combobox"
                | "menuitem"
                | "tabitem"
                | "hyperlink"
                | "splitbutton"
        );
        let is_named_canvas_group = matches!(ct.as_str(), "group" | "pane" | "custom" | "image")
            && ((!n.element.automation_id.trim().is_empty()
                && (n.element.bounding_rect.width() >= 240
                    || n.element.automation_id.eq_ignore_ascii_case("image")))
                || name_l.contains("canvas"));
        if is_high_signal_control || is_named_canvas_group {
            return 0;
        }
        if matches!(ct.as_str(), "window" | "region" | "group") {
            return 2;
        }
        if ct == "pane"
            && (n.element.bounding_rect.width() < 240 || n.element.bounding_rect.height() < 180)
        {
            return 2;
        }
        1
    };

    let inst_toks: Vec<&str> = instruction
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let mut candidates: Vec<(u8, u32, &seadive_core::UiTreeNode)> = obs
        .tree
        .iter()
        .map(|node| {
            let tier = classify_tier(node);
            let combined_text =
                if node.element.automation_id.is_empty() && node.element.help_text.is_empty() {
                    node.element.name.as_str().to_string()
                } else {
                    format!(
                        "{} {} {}",
                        node.element.name, node.element.automation_id, node.element.help_text
                    )
                };
            let mut rel = score_element_with_instruction_tokens(
                &inst_toks,
                target_phrases,
                &combined_text,
                tier == 0,
            );
            if node.element.has_keyboard_focus {
                rel = rel.max(60);
            }
            if node
                .element
                .control_type_name
                .eq_ignore_ascii_case("button")
                && matches!(
                    node.element.name.trim().to_ascii_lowercase().as_str(),
                    "ok" | "submit" | "send" | "save" | "apply" | "confirm" | "yes" | "cancel"
                )
            {
                rel = rel.saturating_add(15);
            }
            (tier, rel, node)
        })
        .collect();
    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| {
                a.2.element
                    .bounding_rect
                    .top
                    .cmp(&b.2.element.bounding_rect.top)
            })
            .then_with(|| {
                a.2.element
                    .bounding_rect
                    .left
                    .cmp(&b.2.element.bounding_rect.left)
            })
            .then_with(|| a.2.element.name.cmp(&b.2.element.name))
    });

    // Reserve 50% of slots for top-scored relevant elements and 50% for evenly distributed
    // viewport landmarks (top/middle/bottom bands) so bottom Submit/OK/composer controls never starve.
    let selected: Vec<&seadive_core::UiTreeNode> = if candidates.len() <= max_elements {
        candidates.into_iter().map(|(_, _, n)| n).collect()
    } else {
        let relevant_quota = max_elements / 2;
        let landmark_quota = max_elements - relevant_quota;
        let mut chosen_ptrs = std::collections::HashSet::with_capacity(max_elements);
        let mut picked = Vec::with_capacity(max_elements);

        for (_, _, n) in candidates.iter().take(relevant_quota) {
            let ptr = (*n) as *const seadive_core::UiTreeNode;
            if chosen_ptrs.insert(ptr) {
                picked.push(*n);
            }
        }

        let mut remaining: Vec<&seadive_core::UiTreeNode> = candidates
            .iter()
            .filter(|(_, _, n)| !chosen_ptrs.contains(&((*n) as *const seadive_core::UiTreeNode)))
            .map(|(_, _, n)| *n)
            .collect();
        remaining.sort_by(|a, b| {
            a.element
                .bounding_rect
                .top
                .cmp(&b.element.bounding_rect.top)
                .then_with(|| {
                    a.element
                        .bounding_rect
                        .left
                        .cmp(&b.element.bounding_rect.left)
                })
        });

        let rem_len = remaining.len();
        if rem_len <= landmark_quota {
            picked.extend(remaining);
        } else if landmark_quota > 0 {
            for slot in 0..landmark_quota {
                let idx = if landmark_quota == 1 {
                    rem_len - 1
                } else {
                    (slot * (rem_len - 1)) / (landmark_quota - 1)
                };
                if let Some(&n) = remaining.get(idx) {
                    let ptr = n as *const seadive_core::UiTreeNode;
                    if chosen_ptrs.insert(ptr) {
                        picked.push(n);
                    }
                }
            }
        }
        picked
    };

    let mut elements = Vec::with_capacity(selected.len());
    for node in selected {
        elements.push(CompactElement {
            id: None,
            name: redacted_capped(&node.element.name, MAX_ELEMENT_NAME_CHARS),
            automation_id: cap_chars(&node.element.automation_id, MAX_AUTOMATION_ID_CHARS),
            control_type: node.element.control_type,
            control_type_name: cap_chars(&node.element.control_type_name, 32),
            rect: node.element.bounding_rect,
            is_enabled: node.element.is_enabled,
            has_focus: node.element.has_keyboard_focus,
            value: node
                .element
                .value
                .as_deref()
                .map(|v| redacted_capped(v, MAX_ELEMENT_NAME_CHARS)),
            toggle_state: node.element.toggle_state,
            is_selected: node.element.is_selected,
            expand_collapse_state: node.element.expand_collapse_state,
            help_text: redacted_capped(&node.element.help_text, MAX_ELEMENT_NAME_CHARS),
            accelerator_key: cap_chars(&node.element.accelerator_key, 48),
        });
    }

    let recent_skip = recent_results.len().saturating_sub(16);
    let redacted_results = recent_results
        .iter()
        .skip(recent_skip)
        .map(|entry| redacted_capped(entry, MAX_RECENT_RESULT_CHARS))
        .collect();

    CompactContext {
        instruction: redacted_capped(instruction, MAX_INSTRUCTION_CHARS),
        active_window,
        windows,
        is_diff: false,
        elements,
        som_marks: Vec::new(),
        sections: Vec::new(),
        browser: None,
        preprocess: None,
        removed_element_ids: Vec::new(),
        recent_results: redacted_results,
        screenshot,
        encoded_image: None,
        high_detail_vision: false,
        prior_turn_messages: Vec::new(),
        escalate_thinking: false,
    }
}

/// Assigns non-overlapping integer `id`s to `ctx.elements` and `ctx.browser.elements`
/// continuing after `ctx.som_marks` IDs so models can target any element with `element_id`.
pub fn assign_unified_element_ids(ctx: &mut CompactContext) {
    let mut next_id = ctx
        .som_marks
        .iter()
        .map(|m| m.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    for el in &mut ctx.elements {
        el.id = Some(next_id);
        next_id = next_id.saturating_add(1);
    }
    if let Some(br) = ctx.browser.as_mut() {
        for dom in &mut br.elements {
            dom.id = Some(next_id);
            next_id = next_id.saturating_add(1);
        }
    }
}

const FULL_SNAPSHOT_INTERVAL: usize = 4;
const DIFF_CHANGE_RATIO_LIMIT: f64 = 0.30;

/// Maintains persistent `element_id` mappings across turns and produces anchored hybrid diffs
/// (full snapshot every 5th turn, on window/URL switch, on failure, or when >= 30% changed).
#[derive(Debug, Default)]
pub struct ElementAnchorState {
    anchor_window_id: Option<WindowId>,
    anchor_browser_key: Option<(String, String)>,
    has_anchor: bool,
    turns_since_full: usize,
    next_id: usize,
    som_ids: HashMap<String, usize>,
    uia_ids: HashMap<String, usize>,
    dom_ids: HashMap<String, usize>,
    prev_som: HashMap<usize, CompactSomMark>,
    prev_uia: HashMap<usize, CompactElement>,
    prev_dom: HashMap<usize, CompactBrowserElement>,
}

impl ElementAnchorState {
    /// Creates an empty anchor state starting IDs at `1`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_id: 1,
            ..Self::default()
        }
    }

    /// Clears all anchored snapshots and ID maps (e.g. after steering to a new goal).
    pub fn reset(&mut self) {
        self.anchor_window_id = None;
        self.anchor_browser_key = None;
        self.has_anchor = false;
        self.turns_since_full = 0;
        self.next_id = 1;
        self.som_ids.clear();
        self.uia_ids.clear();
        self.dom_ids.clear();
        self.prev_som.clear();
        self.prev_uia.clear();
        self.prev_dom.clear();
    }

    fn alloc_id(map: &mut HashMap<String, usize>, next_id: &mut usize, key: String) -> usize {
        if let Some(&existing) = map.get(&key) {
            return existing;
        }
        let id = (*next_id).max(1);
        *next_id = id.saturating_add(1);
        map.insert(key, id);
        id
    }

    fn rect_shifted(a: Rect, b: Rect) -> bool {
        (a.left - b.left).abs() > 16
            || (a.top - b.top).abs() > 16
            || (a.right - b.right).abs() > 16
            || (a.bottom - b.bottom).abs() > 16
    }

    fn uia_changed(prev: &CompactElement, cur: &CompactElement) -> bool {
        prev.name != cur.name
            || prev.automation_id != cur.automation_id
            || prev.is_enabled != cur.is_enabled
            || prev.has_focus != cur.has_focus
            || Self::rect_shifted(prev.rect, cur.rect)
    }

    fn dom_changed(prev: &CompactBrowserElement, cur: &CompactBrowserElement) -> bool {
        prev.label != cur.label
            || prev.text != cur.text
            || prev.role != cur.role
            || prev.tag != cur.tag
            || prev.input_type != cur.input_type
    }

    fn som_changed(prev: &CompactSomMark, cur: &CompactSomMark) -> bool {
        prev.source != cur.source
            || prev.label != cur.label
            || (prev.center.x - cur.center.x).abs() > 16
            || (prev.center.y - cur.center.y).abs() > 16
    }

    /// Assigns stable persistent IDs in-place across turns within the same window/URL scope
    /// WITHOUT stripping unchanged elements — safe for stateless single-turn LLM calls.
    pub fn assign_persistent_ids(&mut self, full_ctx: &mut CompactContext) {
        let win_id = full_ctx.active_window.as_ref().map(|w| w.id);
        let browser_key = full_ctx
            .browser
            .as_ref()
            .map(|b| (b.target_id.clone(), b.url.clone()));
        if self.anchor_window_id != win_id || self.anchor_browser_key != browser_key {
            self.reset();
            self.anchor_window_id = win_id;
            self.anchor_browser_key = browser_key;
        }
        let mut som_counts: HashMap<String, usize> = HashMap::new();
        for mark in &mut full_ctx.som_marks {
            let base = format!(
                "{}|{}|{},{}",
                mark.source,
                mark.label,
                mark.rect.left / 24,
                mark.rect.top / 24
            );
            let occ = som_counts.entry(base.clone()).or_insert(0);
            let key = format!("{base}#{occ}");
            *occ += 1;
            mark.id = Self::alloc_id(&mut self.som_ids, &mut self.next_id, key);
        }
        let mut uia_counts: HashMap<String, usize> = HashMap::new();
        for el in &mut full_ctx.elements {
            let base = format!("{}|{}|{}", el.control_type, el.automation_id, el.name);
            let occ = uia_counts.entry(base.clone()).or_insert(0);
            let key = format!("{base}#{occ}");
            *occ += 1;
            el.id = Some(Self::alloc_id(&mut self.uia_ids, &mut self.next_id, key));
        }
        if let Some(br) = full_ctx.browser.as_mut() {
            let mut dom_counts: HashMap<String, usize> = HashMap::new();
            for dom in &mut br.elements {
                let occ = dom_counts.entry(dom.selector.clone()).or_insert(0);
                let key = if *occ == 0 {
                    dom.selector.clone()
                } else {
                    format!("{}#{occ}", dom.selector)
                };
                *occ += 1;
                dom.id = Some(Self::alloc_id(&mut self.dom_ids, &mut self.next_id, key));
            }
        }
        full_ctx.is_diff = false;
        full_ctx.removed_element_ids.clear();
        self.has_anchor = true;
    }

    /// Assigns stable persistent IDs in-place onto `full_ctx` (retaining ALL current elements
    /// in `full_ctx` for target resolution) and returns the wire payload to send to the LLM
    /// (compact diff when eligible, full anchor snapshot otherwise). Moves `screenshot` into
    /// the returned wire context without cloning frame pixels.
    pub fn assign_ids_and_build_wire_context(
        &mut self,
        full_ctx: &mut CompactContext,
        prev_turn_ok: bool,
    ) -> CompactContext {
        let win_id = full_ctx.active_window.as_ref().map(|w| w.id);
        let browser_key = full_ctx
            .browser
            .as_ref()
            .map(|b| (b.target_id.clone(), b.url.clone()));
        let scope_same = self.anchor_window_id == win_id && self.anchor_browser_key == browser_key;
        if !scope_same {
            self.reset();
            self.anchor_window_id = win_id;
            self.anchor_browser_key = browser_key;
        }

        let mut som_counts: HashMap<String, usize> = HashMap::new();
        for mark in &mut full_ctx.som_marks {
            let base = format!(
                "{}|{}|{},{}",
                mark.source,
                mark.label,
                mark.rect.left / 24,
                mark.rect.top / 24
            );
            let occ = som_counts.entry(base.clone()).or_insert(0);
            let key = format!("{base}#{occ}");
            *occ += 1;
            mark.id = Self::alloc_id(&mut self.som_ids, &mut self.next_id, key);
        }

        let mut uia_counts: HashMap<String, usize> = HashMap::new();
        for el in &mut full_ctx.elements {
            let base = format!("{}|{}|{}", el.control_type, el.automation_id, el.name);
            let occ = uia_counts.entry(base.clone()).or_insert(0);
            let key = format!("{base}#{occ}");
            *occ += 1;
            el.id = Some(Self::alloc_id(&mut self.uia_ids, &mut self.next_id, key));
        }

        if let Some(br) = full_ctx.browser.as_mut() {
            let mut dom_counts: HashMap<String, usize> = HashMap::new();
            for dom in &mut br.elements {
                let occ = dom_counts.entry(dom.selector.clone()).or_insert(0);
                let key = if *occ == 0 {
                    dom.selector.clone()
                } else {
                    format!("{}#{occ}", dom.selector)
                };
                *occ += 1;
                dom.id = Some(Self::alloc_id(&mut self.dom_ids, &mut self.next_id, key));
            }
        }

        let mut cur_som = HashMap::with_capacity(full_ctx.som_marks.len());
        let mut changed_som = Vec::new();
        for mark in &full_ctx.som_marks {
            if self
                .prev_som
                .get(&mark.id)
                .is_none_or(|prev| Self::som_changed(prev, mark))
            {
                changed_som.push(mark.clone());
            }
            cur_som.insert(mark.id, mark.clone());
        }

        let mut cur_uia = HashMap::with_capacity(full_ctx.elements.len());
        let mut changed_uia = Vec::new();
        for el in &full_ctx.elements {
            let Some(id) = el.id else { continue };
            if self
                .prev_uia
                .get(&id)
                .is_none_or(|prev| Self::uia_changed(prev, el))
            {
                changed_uia.push(el.clone());
            }
            cur_uia.insert(id, el.clone());
        }

        let mut cur_dom = HashMap::new();
        let mut changed_dom = Vec::new();
        if let Some(br) = &full_ctx.browser {
            cur_dom.reserve(br.elements.len());
            for dom in &br.elements {
                let Some(id) = dom.id else { continue };
                if self
                    .prev_dom
                    .get(&id)
                    .is_none_or(|prev| Self::dom_changed(prev, dom))
                {
                    changed_dom.push(dom.clone());
                }
                cur_dom.insert(id, dom.clone());
            }
        }

        let mut removed_ids = Vec::new();
        for &id in self.prev_som.keys() {
            if !cur_som.contains_key(&id) {
                removed_ids.push(id);
            }
        }
        for &id in self.prev_uia.keys() {
            if !cur_uia.contains_key(&id) {
                removed_ids.push(id);
            }
        }
        for &id in self.prev_dom.keys() {
            if !cur_dom.contains_key(&id) {
                removed_ids.push(id);
            }
        }
        removed_ids.sort_unstable();

        let prev_total = self.prev_som.len() + self.prev_uia.len() + self.prev_dom.len();
        let cur_total = cur_som.len() + cur_uia.len() + cur_dom.len();
        let denom = prev_total.max(cur_total).max(1);
        let delta_count =
            changed_som.len() + changed_uia.len() + changed_dom.len() + removed_ids.len();
        let change_ratio = delta_count as f64 / denom as f64;

        let can_diff = self.has_anchor
            && scope_same
            && prev_turn_ok
            && self.turns_since_full < FULL_SNAPSHOT_INTERVAL
            && change_ratio < DIFF_CHANGE_RATIO_LIMIT;

        self.prev_som = cur_som;
        self.prev_uia = cur_uia;
        self.prev_dom = cur_dom;
        self.has_anchor = true;

        // Move screenshot pixels out before cloning metadata so no image buffer is duplicated.
        let screenshot = full_ctx.screenshot.take();
        let mut wire = full_ctx.clone();
        wire.screenshot = screenshot;

        if can_diff {
            self.turns_since_full += 1;
            wire.is_diff = true;
            wire.som_marks = changed_som;
            wire.elements = changed_uia;
            if let Some(br) = wire.browser.as_mut() {
                br.elements = changed_dom;
            }
            wire.removed_element_ids = removed_ids;
        } else {
            self.turns_since_full = 0;
            wire.is_diff = false;
            wire.removed_element_ids.clear();
        }
        wire
    }
}

/// Downscales oversized/HiDPI screenshots so the longest edge is at most `max_long_edge`,
/// returning `(scaled_frame, scale_x, scale_y)` where `physical_coord = scaled_coord * scale`.
#[must_use]
pub fn downscale_frame_for_vlm(
    frame: &CapturedFrame,
    max_long_edge: u32,
) -> (CapturedFrame, f64, f64) {
    let expected = CapturedFrame::expected_len(frame.width, frame.height);
    if frame.width == 0
        || frame.height == 0
        || max_long_edge == 0
        || frame.bgra_pixels.len() != expected
        || frame.width.max(frame.height) <= max_long_edge
    {
        return (frame.clone(), 1.0, 1.0);
    }

    let sw = frame.width;
    let sh = frame.height;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (dw, dh) = if sw >= sh {
        let ratio = f64::from(max_long_edge) / f64::from(sw);
        (
            max_long_edge.max(1),
            ((f64::from(sh) * ratio).round() as u32).max(1),
        )
    } else {
        let ratio = f64::from(max_long_edge) / f64::from(sh);
        (
            ((f64::from(sw) * ratio).round() as u32).max(1),
            max_long_edge.max(1),
        )
    };

    let scale_x = f64::from(sw) / f64::from(dw);
    let scale_y = f64::from(sh) / f64::from(dh);
    let sw_us = sw as usize;
    let sh_us = sh as usize;
    let dw_us = dw as usize;
    let dh_us = dh as usize;
    let src_row_bytes = sw_us * 4;
    let dst_row_bytes = dw_us * 4;

    let mut x_spans = Vec::with_capacity(dw_us);
    for dx in 0..dw {
        let sx0 = ((u64::from(dx) * u64::from(sw)) / u64::from(dw)) as usize;
        let sx1 = (((u64::from(dx + 1) * u64::from(sw)).div_ceil(u64::from(dw))) as usize)
            .max(sx0 + 1)
            .min(sw_us);
        x_spans.push((sx0, sx1));
    }

    let mut y_spans = Vec::with_capacity(dh_us);
    for dy in 0..dh {
        let sy0 = ((u64::from(dy) * u64::from(sh)) / u64::from(dh)) as usize;
        let sy1 = (((u64::from(dy + 1) * u64::from(sh)).div_ceil(u64::from(dh))) as usize)
            .max(sy0 + 1)
            .min(sh_us);
        y_spans.push((sy0, sy1));
    }

    // Exact fixed-point reciprocals `(2^32 + c - 1) / c` give bit-identical `sum / count` for c <= 256.
    const RECIP_SHIFT: u32 = 32;
    let mut inv_lut = [0u64; 257];
    for (c, slot) in inv_lut.iter_mut().enumerate().skip(1) {
        *slot = (1u64 << RECIP_SHIFT).div_ceil(c as u64);
    }

    #[inline(always)]
    fn quantize_sum(sum: u64, count: usize, inv_lut: &[u64; 257]) -> u8 {
        if let Some(&inv) = inv_lut.get(count) {
            ((sum * inv) >> RECIP_SHIFT) as u8
        } else {
            (sum / count as u64) as u8
        }
    }

    let mut dst = vec![0u8; CapturedFrame::expected_len(dw, dh)];
    let src = &frame.bgra_pixels;

    for (dy, &(sy0, sy1)) in y_spans.iter().enumerate() {
        let dst_row = &mut dst[dy * dst_row_bytes..(dy + 1) * dst_row_bytes];
        let y_count = sy1 - sy0;

        if y_count == 1 {
            let row0 = &src[sy0 * src_row_bytes..(sy0 + 1) * src_row_bytes];
            for (&(sx0, sx1), dst_px) in x_spans.iter().zip(dst_row.chunks_exact_mut(4)) {
                let x_count = sx1 - sx0;
                if x_count == 1 {
                    let p = sx0 * 4;
                    dst_px.copy_from_slice(&row0[p..p + 4]);
                } else if x_count == 2 {
                    let p = sx0 * 4;
                    dst_px[0] = ((u16::from(row0[p]) + u16::from(row0[p + 4])) >> 1) as u8;
                    dst_px[1] = ((u16::from(row0[p + 1]) + u16::from(row0[p + 5])) >> 1) as u8;
                    dst_px[2] = ((u16::from(row0[p + 2]) + u16::from(row0[p + 6])) >> 1) as u8;
                    dst_px[3] = ((u16::from(row0[p + 3]) + u16::from(row0[p + 7])) >> 1) as u8;
                } else {
                    let (mut sb, mut sg, mut sr, mut sa) = (0u64, 0u64, 0u64, 0u64);
                    for px in row0[sx0 * 4..sx1 * 4].chunks_exact(4) {
                        sb += u64::from(px[0]);
                        sg += u64::from(px[1]);
                        sr += u64::from(px[2]);
                        sa += u64::from(px[3]);
                    }
                    dst_px[0] = quantize_sum(sb, x_count, &inv_lut);
                    dst_px[1] = quantize_sum(sg, x_count, &inv_lut);
                    dst_px[2] = quantize_sum(sr, x_count, &inv_lut);
                    dst_px[3] = quantize_sum(sa, x_count, &inv_lut);
                }
            }
            continue;
        }

        if y_count == 2 {
            let row0 = &src[sy0 * src_row_bytes..(sy0 + 1) * src_row_bytes];
            let row1 = &src[(sy0 + 1) * src_row_bytes..(sy0 + 2) * src_row_bytes];
            for (&(sx0, sx1), dst_px) in x_spans.iter().zip(dst_row.chunks_exact_mut(4)) {
                let x_count = sx1 - sx0;
                if x_count == 1 {
                    let p = sx0 * 4;
                    dst_px[0] = ((u16::from(row0[p]) + u16::from(row1[p])) >> 1) as u8;
                    dst_px[1] = ((u16::from(row0[p + 1]) + u16::from(row1[p + 1])) >> 1) as u8;
                    dst_px[2] = ((u16::from(row0[p + 2]) + u16::from(row1[p + 2])) >> 1) as u8;
                    dst_px[3] = ((u16::from(row0[p + 3]) + u16::from(row1[p + 3])) >> 1) as u8;
                } else if x_count == 2 {
                    let p = sx0 * 4;
                    dst_px[0] = ((u16::from(row0[p])
                        + u16::from(row0[p + 4])
                        + u16::from(row1[p])
                        + u16::from(row1[p + 4]))
                        >> 2) as u8;
                    dst_px[1] = ((u16::from(row0[p + 1])
                        + u16::from(row0[p + 5])
                        + u16::from(row1[p + 1])
                        + u16::from(row1[p + 5]))
                        >> 2) as u8;
                    dst_px[2] = ((u16::from(row0[p + 2])
                        + u16::from(row0[p + 6])
                        + u16::from(row1[p + 2])
                        + u16::from(row1[p + 6]))
                        >> 2) as u8;
                    dst_px[3] = ((u16::from(row0[p + 3])
                        + u16::from(row0[p + 7])
                        + u16::from(row1[p + 3])
                        + u16::from(row1[p + 7]))
                        >> 2) as u8;
                } else {
                    let (mut sb, mut sg, mut sr, mut sa) = (0u64, 0u64, 0u64, 0u64);
                    for (p0, p1) in row0[sx0 * 4..sx1 * 4]
                        .chunks_exact(4)
                        .zip(row1[sx0 * 4..sx1 * 4].chunks_exact(4))
                    {
                        sb += u64::from(p0[0]) + u64::from(p1[0]);
                        sg += u64::from(p0[1]) + u64::from(p1[1]);
                        sr += u64::from(p0[2]) + u64::from(p1[2]);
                        sa += u64::from(p0[3]) + u64::from(p1[3]);
                    }
                    let count = 2 * x_count;
                    dst_px[0] = quantize_sum(sb, count, &inv_lut);
                    dst_px[1] = quantize_sum(sg, count, &inv_lut);
                    dst_px[2] = quantize_sum(sr, count, &inv_lut);
                    dst_px[3] = quantize_sum(sa, count, &inv_lut);
                }
            }
            continue;
        }

        for (&(sx0, sx1), dst_px) in x_spans.iter().zip(dst_row.chunks_exact_mut(4)) {
            let (mut sb, mut sg, mut sr, mut sa) = (0u64, 0u64, 0u64, 0u64);
            let x_count = sx1 - sx0;
            for sy in sy0..sy1 {
                let row = &src[sy * src_row_bytes + sx0 * 4..sy * src_row_bytes + sx1 * 4];
                for px in row.chunks_exact(4) {
                    sb += u64::from(px[0]);
                    sg += u64::from(px[1]);
                    sr += u64::from(px[2]);
                    sa += u64::from(px[3]);
                }
            }
            let count = y_count * x_count;
            dst_px[0] = quantize_sum(sb, count, &inv_lut);
            dst_px[1] = quantize_sum(sg, count, &inv_lut);
            dst_px[2] = quantize_sum(sr, count, &inv_lut);
            dst_px[3] = quantize_sum(sa, count, &inv_lut);
        }
    }

    (
        CapturedFrame {
            width: dw,
            height: dh,
            bgra_pixels: dst,
        },
        scale_x,
        scale_y,
    )
}

/// Encodes a BGRA8 [`CapturedFrame`] into raw PNG bytes.
pub fn encode_frame_png_bytes(frame: &CapturedFrame) -> Result<Vec<u8>, IntelligenceError> {
    if frame.width == 0 || frame.height == 0 {
        return Err(IntelligenceError::ContextError {
            reason: "cannot encode empty frame".to_string(),
        });
    }
    let expected = CapturedFrame::expected_len(frame.width, frame.height);
    if frame.bgra_pixels.len() != expected {
        return Err(IntelligenceError::ContextError {
            reason: format!(
                "frame buffer length {} does not match {}x{} ({expected} bytes)",
                frame.bgra_pixels.len(),
                frame.width,
                frame.height
            ),
        });
    }

    let w_us = frame.width as usize;
    let h_us = frame.height as usize;
    let rgb_len = w_us.saturating_mul(h_us).saturating_mul(3);
    let src_row_bytes = w_us * 4;
    let dst_row_bytes = w_us * 3;
    const STRIPE_ROWS: usize = 16;
    let mut stripe_rgb = vec![0u8; dst_row_bytes * STRIPE_ROWS.min(h_us)];

    // Stream BGRA -> RGB stripes directly into DEFLATE Level(1) + Sub filter (~4-5x faster CPU
    // than Balanced+Adaptive while avoiding a multi-megabyte full-frame RGB allocation).
    let mut png_bytes = Vec::with_capacity((rgb_len / 12).max(4096));
    {
        let cursor = Cursor::new(&mut png_bytes);
        let mut encoder = png::Encoder::new(cursor, frame.width, frame.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_deflate_compression(png::DeflateCompression::Level(1));
        encoder.set_filter(png::Filter::Sub);
        let mut writer = encoder
            .write_header()
            .map_err(|e| IntelligenceError::ContextError {
                reason: format!("PNG header error: {e}"),
            })?;
        let mut stream = writer.stream_writer_with_size(64 * 1024).map_err(|e| {
            IntelligenceError::ContextError {
                reason: format!("PNG stream writer error: {e}"),
            }
        })?;

        for src_chunk in frame.bgra_pixels.chunks(src_row_bytes * STRIPE_ROWS) {
            let chunk_pixels = src_chunk.len() / 4;
            let dst_slice = &mut stripe_rgb[..chunk_pixels * 3];
            for (src, dst) in src_chunk.chunks_exact(4).zip(dst_slice.chunks_exact_mut(3)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
            }
            stream
                .write_all(dst_slice)
                .map_err(|e| IntelligenceError::ContextError {
                    reason: format!("PNG encode error: {e}"),
                })?;
        }
        stream
            .finish()
            .map_err(|e| IntelligenceError::ContextError {
                reason: format!("PNG finish error: {e}"),
            })?;
    }
    Ok(png_bytes)
}

/// Formats a [`CompactContext`] into a dense, token-lean line-oriented representation
/// (~4-6x fewer tokens than verbose nested JSON keys) while preserving exact IDs, rects,
/// selectors, pre-resolved hints, and prefix-cache ordering (static fields first, volatile last).
#[must_use]
pub fn format_compact_prompt_context(mode: &str, ctx: &CompactContext) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(2048);
    // Prefix-cache ordering: static task/window/app baseline first, volatile deltas last.
    let _ = writeln!(out, "MODE: {mode}");
    let _ = writeln!(out, "GOAL: {}", ctx.instruction);

    if let Some(pre) = &ctx.preprocess {
        if let Some(app) = &pre.resolved_app {
            let _ = writeln!(
                out,
                "APP: name=\"{}\" open={} wid={} aumid={}",
                app.name,
                app.already_open,
                app.window_id
                    .map_or_else(|| "-".to_string(), |v| v.to_string()),
                app.aumid.as_deref().unwrap_or("-")
            );
        }
        if let Some(br) = &pre.resolved_browser {
            let _ = writeln!(
                out,
                "BROWSER_EXE: name=\"{}\" exe=\"{}\" cdp={} default={}",
                br.name, br.executable, br.supports_cdp, br.is_default
            );
        }
        if !pre.required_tools.is_empty() {
            let _ = writeln!(out, "REQ_TOOLS: {}", pre.required_tools.join(","));
        }
        if !pre.forbidden_tools.is_empty() {
            let _ = writeln!(out, "FORBID_TOOLS: {}", pre.forbidden_tools.join(","));
        }
        if pre.requires_annotation {
            let _ = writeln!(out, "MUST_ANNOTATE: true");
        }
        if pre.requires_drawing {
            let _ = writeln!(out, "MUST_DRAW: true");
        }
        if !pre.quoted_literals.is_empty() {
            let _ = writeln!(out, "QUOTED: {}", pre.quoted_literals.join(" | "));
        }
    }

    if !ctx.windows.is_empty() {
        let _ = writeln!(out, "WINDOWS:");
        for w in &ctx.windows {
            let _ = writeln!(
                out,
                "  {} \"{}\" ({}) [{},{}..{},{}]{}{}",
                w.id.0,
                w.title,
                w.process_name.as_deref().unwrap_or("-"),
                w.rect.left,
                w.rect.top,
                w.rect.right,
                w.rect.bottom,
                if w.is_foreground { " fg" } else { "" },
                if w.is_minimized { " min" } else { "" }
            );
        }
    }

    if let Some(w) = &ctx.active_window {
        let _ = writeln!(
            out,
            "ACTIVE: {} \"{}\" ({}) [{},{}..{},{}] dpi={}{}",
            w.id.0,
            w.title,
            w.process_name.as_deref().unwrap_or("-"),
            w.rect.left,
            w.rect.top,
            w.rect.right,
            w.rect.bottom,
            w.dpi,
            if w.is_minimized { " min" } else { "" }
        );
    }

    if ctx.is_diff {
        let _ = writeln!(out, "DIFF: true");
        if !ctx.removed_element_ids.is_empty() {
            let ids: Vec<String> = ctx
                .removed_element_ids
                .iter()
                .map(|id| format!("#{id}"))
                .collect();
            let _ = writeln!(out, "REMOVED: {}", ids.join(","));
        }
    }

    if !ctx.elements.is_empty() {
        let _ = writeln!(out, "UI_ELEMENTS (id type name [l,t..r,b] flags/state):");
        for el in &ctx.elements {
            let id = el.id.unwrap_or(0);
            let _ = write!(out, "  #{id} {} \"{}\"", el.control_type_name, el.name);
            if !el.automation_id.is_empty() {
                let _ = write!(out, " aid={}", el.automation_id);
            }
            let _ = write!(
                out,
                " [{},{}..{},{}]",
                el.rect.left, el.rect.top, el.rect.right, el.rect.bottom
            );
            if !el.is_enabled {
                let _ = write!(out, " dis");
            }
            if el.has_focus {
                let _ = write!(out, " focus");
            }
            if let Some(val) = &el.value {
                let _ = write!(out, " val=\"{val}\"");
            }
            if let Some(ts) = el.toggle_state {
                let label = match ts {
                    1 => "on",
                    2 => "mid",
                    _ => "off",
                };
                let _ = write!(out, " chk={label}");
            }
            if el.is_selected == Some(true) {
                let _ = write!(out, " sel");
            }
            if let Some(ec) = el.expand_collapse_state {
                match ec {
                    0 => {
                        let _ = write!(out, " col");
                    }
                    1 => {
                        let _ = write!(out, " exp");
                    }
                    2 => {
                        let _ = write!(out, " part");
                    }
                    _ => {}
                }
            }
            if !el.help_text.is_empty() && el.help_text != el.name {
                let _ = write!(out, " tip=\"{}\"", el.help_text);
            }
            if !el.accelerator_key.is_empty() {
                let _ = write!(out, " key=\"{}\"", el.accelerator_key);
            }
            let _ = writeln!(out);
        }
    }

    if let Some(br) = &ctx.browser {
        let _ = writeln!(
            out,
            "BROWSER port={} tid={} url={} title=\"{}\"",
            br.port, br.target_id, br.url, br.title
        );
        if let Some(st) = &br.page_state {
            let _ = writeln!(out, "PAGE: {st}");
        }
        if !br.elements.is_empty() {
            let _ = writeln!(out, "DOM (id tag sel label/text):");
            for dom in &br.elements {
                let id = dom.id.unwrap_or(0);
                let _ = write!(out, "  #{id} {} {}", dom.tag, dom.selector);
                if !dom.role.is_empty() {
                    let _ = write!(out, " role={}", dom.role);
                }
                if !dom.input_type.is_empty() {
                    let _ = write!(out, " type={}", dom.input_type);
                }
                if !dom.label.is_empty() {
                    let _ = write!(out, " lbl=\"{}\"", dom.label);
                }
                if !dom.text.is_empty() && dom.text != dom.label {
                    let _ = write!(out, " txt=\"{}\"", dom.text);
                }
                let _ = writeln!(out);
            }
        }
    }

    if let Some(pre) = &ctx.preprocess
        && !pre.pre_matched_targets.is_empty()
    {
        let _ = writeln!(out, "MATCHED:");
        for m in pre.pre_matched_targets.iter().take(12) {
            let _ = writeln!(
                out,
                "  {} \"{}\" score={} {}",
                m.source,
                m.label,
                m.score,
                m.rect.map_or_else(
                    || "-".to_string(),
                    |r| format!("[{},{}..{},{}]", r.left, r.top, r.right, r.bottom)
                )
            );
        }
    }

    // Deduplicate SoM marks that share label & near-identical center with an already-listed UI element
    // so we stop paying tokens twice for every visible control.
    if !ctx.som_marks.is_empty() {
        let mut wrote_header = false;
        for mark in &ctx.som_marks {
            let dup_uia = mark.source == "uia"
                || ctx.elements.iter().any(|el| {
                    !el.name.is_empty()
                        && el.name.eq_ignore_ascii_case(&mark.label)
                        && el.rect.center().is_some_and(|c| {
                            (c.x - mark.center.x).abs() <= 14 && (c.y - mark.center.y).abs() <= 14
                        })
                });
            if dup_uia {
                continue;
            }
            if !wrote_header {
                let _ = writeln!(out, "SOM (id src label @x,y [l,t..r,b]):");
                wrote_header = true;
            }
            let _ = writeln!(
                out,
                "  #{} {} \"{}\" @{},{} [{},{}..{},{}]",
                mark.id,
                mark.source,
                mark.label,
                mark.center.x,
                mark.center.y,
                mark.rect.left,
                mark.rect.top,
                mark.rect.right,
                mark.rect.bottom
            );
        }
    }

    if !ctx.sections.is_empty() {
        let _ = writeln!(out, "SECTIONS:");
        for s in ctx.sections.iter().take(12) {
            let _ = writeln!(
                out,
                "  {} [{},{}..{},{}]",
                s.label, s.rect.left, s.rect.top, s.rect.right, s.rect.bottom
            );
        }
    }

    if !ctx.recent_results.is_empty() {
        let _ = writeln!(out, "RECENT:");
        for r in &ctx.recent_results {
            let _ = writeln!(out, "  - {r}");
        }
    }

    out
}

/// Encodes a BGRA8 [`CapturedFrame`] into a `data:image/png;base64,...` URL for vision fallback.
pub fn encode_frame_png_data_url(frame: &CapturedFrame) -> Result<String, IntelligenceError> {
    let png_bytes = encode_frame_png_bytes(frame)?;
    let b64_len = png_bytes.len().div_ceil(3) * 4;
    let mut url = String::with_capacity("data:image/png;base64,".len() + b64_len);
    url.push_str("data:image/png;base64,");
    STANDARD.encode_string(&png_bytes, &mut url);
    Ok(url)
}
