//! Strict JSON Schemas (`response_format: { type: "json_schema", strict: true }`)
//! for OpenAI and OpenAI-compatible structured outputs, cached statically for zero
//! per-request allocation and byte-identical server-side grammar/prefix caching.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use seadive_core::{ActionKind, ActionTarget, CanvasPrimitive, VerificationSpec};
use serde_json::{Map, Value, json};

use crate::preprocess::PromptPreprocessResult;

/// Bitmask controlling dynamic schema tool gating so unused heavy schemas (`draw_canvas`,
/// `annotate_screen`, `fs_*`, `run_process`, `browser_*`) are stripped per task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToolGateFlags(pub u8);

impl ToolGateFlags {
    pub const DRAW: u8 = 1 << 0;
    pub const ANNOTATE: u8 = 1 << 1;
    pub const FS: u8 = 1 << 2;
    pub const PROCESS: u8 = 1 << 3;
    pub const BROWSER: u8 = 1 << 4;
    pub const ALL: Self =
        Self(Self::DRAW | Self::ANNOTATE | Self::FS | Self::PROCESS | Self::BROWSER);

    #[must_use]
    pub fn from_preprocess(pre: Option<&PromptPreprocessResult>, has_browser: bool) -> Self {
        let Some(p) = pre else {
            return Self::ALL;
        };
        let mut bits = 0u8;
        if p.requires_drawing {
            bits |= Self::DRAW;
        }
        if p.requires_annotation {
            bits |= Self::ANNOTATE;
        }
        if p.required_tools.iter().any(|t| t == "fs_tools") {
            bits |= Self::FS;
        }
        if has_browser
            || p.required_tools
                .iter()
                .any(|t| t == "browser" || t == "browser_cdp" || t == "launch_browser")
        {
            bits |= Self::BROWSER;
        }
        // Keep `process` enabled when ambiguous or explicitly not excluded by pure UI/annotation tasks.
        if !p.requires_annotation && !p.requires_drawing {
            bits |= Self::PROCESS;
            bits |= Self::FS;
        }
        Self(bits)
    }

    #[must_use]
    pub const fn allows(self, flag: u8) -> bool {
        (self.0 & flag) != 0
    }
}

/// Returns a cached strict `turn_plan` `response_format` filtered by `flags`.
#[must_use]
pub fn turn_plan_response_format_gated(flags: ToolGateFlags) -> Value {
    static CACHE: OnceLock<Mutex<HashMap<u8, Value>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = cache.lock() {
        return guard
            .entry(flags.0)
            .or_insert_with(|| wrap_json_schema("turn_plan", build_turn_plan_schema_gated(flags)))
            .clone();
    }
    wrap_json_schema("turn_plan", build_turn_plan_schema_gated(flags))
}

/// Cached `response_format` JSON payload for a structured schema target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructuredSchemaKind {
    TurnPlan,
    AgentPlan,
    Interpretation,
    RecoveryPlan,
    Transcript,
}

impl StructuredSchemaKind {
    /// Returns the static `response_format` object suitable for strict structured outputs.
    #[must_use]
    pub fn response_format_value(self) -> &'static Value {
        match self {
            Self::TurnPlan => turn_plan_response_format(),
            Self::AgentPlan => agent_plan_response_format(),
            Self::Interpretation => interpretation_response_format(),
            Self::RecoveryPlan => recovery_plan_response_format(),
            Self::Transcript => transcript_response_format(),
        }
    }

    /// Returns the schema name used by providers.
    #[must_use]
    pub const fn schema_name(self) -> &'static str {
        match self {
            Self::TurnPlan => "turn_plan",
            Self::AgentPlan => "agent_plan",
            Self::Interpretation => "interpretation",
            Self::RecoveryPlan => "recovery_plan",
            Self::Transcript => "transcript",
        }
    }
}

/// Fallback `response_format` when strict `json_schema` is rejected by a third-party server.
#[must_use]
pub fn json_object_response_format() -> &'static Value {
    static VAL: OnceLock<Value> = OnceLock::new();
    VAL.get_or_init(|| json!({ "type": "json_object" }))
}

fn turn_plan_response_format() -> &'static Value {
    static VAL: OnceLock<Value> = OnceLock::new();
    VAL.get_or_init(|| wrap_json_schema("turn_plan", build_turn_plan_schema()))
}

fn agent_plan_response_format() -> &'static Value {
    static VAL: OnceLock<Value> = OnceLock::new();
    VAL.get_or_init(|| wrap_json_schema("agent_plan", build_agent_plan_schema()))
}

fn interpretation_response_format() -> &'static Value {
    static VAL: OnceLock<Value> = OnceLock::new();
    VAL.get_or_init(|| wrap_json_schema("interpretation", build_interpretation_schema()))
}

fn recovery_plan_response_format() -> &'static Value {
    static VAL: OnceLock<Value> = OnceLock::new();
    VAL.get_or_init(|| wrap_json_schema("recovery_plan", build_recovery_plan_schema()))
}

fn transcript_response_format() -> &'static Value {
    static VAL: OnceLock<Value> = OnceLock::new();
    VAL.get_or_init(|| wrap_json_schema("transcript", build_transcript_schema()))
}

fn wrap_json_schema(name: &str, schema: Value) -> Value {
    json!({
        "type": "json_schema",
        "json_schema": {
            "name": name,
            "strict": true,
            "schema": schema,
        }
    })
}

fn strict_object(props: Vec<(&str, Value)>) -> Value {
    let mut properties = Map::with_capacity(props.len());
    let mut required = Vec::with_capacity(props.len());
    for (k, v) in props {
        required.push(Value::String(k.to_string()));
        properties.insert(k.to_string(), v);
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn string_enum(values: &[&str]) -> Value {
    json!({
        "type": "string",
        "enum": values,
    })
}

fn str_type() -> Value {
    json!({ "type": "string" })
}

fn int_type() -> Value {
    json!({ "type": "integer" })
}

fn bool_type() -> Value {
    json!({ "type": "boolean" })
}

fn nullable(inner: Value) -> Value {
    json!({ "anyOf": [inner, { "type": "null" }] })
}

fn array_of(items: Value) -> Value {
    json!({
        "type": "array",
        "items": items,
    })
}

fn def_ref(name: &str) -> Value {
    json!({ "$ref": format!("#/$defs/{name}") })
}

fn action_defs(flags: ToolGateFlags) -> Value {
    let screen_point = strict_object(vec![("x", int_type()), ("y", int_type())]);
    let window_point = strict_object(vec![
        ("window", int_type()),
        ("x", int_type()),
        ("y", int_type()),
    ]);
    let rect = strict_object(vec![
        ("left", int_type()),
        ("top", int_type()),
        ("right", int_type()),
        ("bottom", int_type()),
    ]);
    let mouse_button = string_enum(&["left", "right", "middle"]);
    let ui_query = strict_object(vec![
        ("name", nullable(str_type())),
        ("automation_id", nullable(str_type())),
        ("control_type", nullable(int_type())),
        ("max_results", int_type()),
    ]);
    let ui_target_ref = strict_object(vec![
        ("window", int_type()),
        ("runtime_id", array_of(int_type())),
        ("fallback_query", def_ref("ui_query")),
    ]);
    let action_target = json!({
        "anyOf": [
            strict_object(vec![
                ("kind", string_enum(&["uia_element"])),
                ("value", def_ref("ui_target_ref")),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["screen_point"])),
                ("value", def_ref("screen_point")),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["window_point"])),
                ("value", def_ref("window_point")),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["window_handle"])),
                ("value", int_type()),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["browser_dom"])),
                (
                    "value",
                    strict_object(vec![
                        ("target_id", str_type()),
                        ("selector", str_type()),
                    ]),
                ),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["element_id"])),
                ("value", int_type()),
            ]),
        ]
    });
    let screen_annotation = strict_object(vec![
        (
            "shape",
            string_enum(&[
                "box", "circle", "ellipse", "line", "arrow", "polyline", "spline", "arc", "bezier",
                "path", "text", "badge", "card", "progress", "svg",
            ]),
        ),
        ("color", string_enum(&["cyan", "amber", "green", "red"])),
        ("id", nullable(str_type())),
        ("rect", nullable(def_ref("rect"))),
        ("point", nullable(def_ref("screen_point"))),
        ("radius", nullable(int_type())),
        ("rx", nullable(int_type())),
        ("ry", nullable(int_type())),
        ("start_deg", nullable(int_type())),
        ("end_deg", nullable(int_type())),
        ("from", nullable(def_ref("screen_point"))),
        ("to", nullable(def_ref("screen_point"))),
        ("control", nullable(def_ref("screen_point"))),
        ("control2", nullable(def_ref("screen_point"))),
        ("points", nullable(array_of(def_ref("screen_point")))),
        ("closed", bool_type()),
        ("d", nullable(str_type())),
        ("svg", nullable(str_type())),
        ("label", nullable(str_type())),
        ("value", nullable(str_type())),
        ("progress_pct", nullable(int_type())),
        ("step", nullable(int_type())),
        ("stroke_hex", nullable(str_type())),
        ("fill_hex", nullable(str_type())),
        ("stroke_width_tenths", nullable(int_type())),
        ("dashed", bool_type()),
        ("filled", bool_type()),
        ("opacity_pct", nullable(int_type())),
        ("font_size", nullable(int_type())),
        ("bold", bool_type()),
        (
            "arrow_head",
            nullable(string_enum(&["end", "none", "both", "curved"])),
        ),
        ("z_index", int_type()),
        ("rotation_deg", int_type()),
        (
            "animation",
            string_enum(&["none", "fade_in", "pulse", "draw_in"]),
        ),
        ("ttl_ms", nullable(int_type())),
    ]);
    let canvas_primitive = json!({
        "anyOf": [
            strict_object(vec![
                ("kind", string_enum(&["line"])),
                ("from", def_ref("screen_point")),
                ("to", def_ref("screen_point")),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["polyline"])),
                ("points", array_of(def_ref("screen_point"))),
                ("closed", bool_type()),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["spline"])),
                ("points", array_of(def_ref("screen_point"))),
                ("closed", bool_type()),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["circle"])),
                ("center", def_ref("screen_point")),
                ("radius", int_type()),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["ellipse"])),
                ("center", def_ref("screen_point")),
                ("rx", int_type()),
                ("ry", int_type()),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["arc"])),
                ("center", def_ref("screen_point")),
                ("rx", int_type()),
                ("ry", int_type()),
                ("start_deg", int_type()),
                ("end_deg", int_type()),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["rect"])),
                ("left", int_type()),
                ("top", int_type()),
                ("right", int_type()),
                ("bottom", int_type()),
            ]),
            strict_object(vec![
                ("kind", string_enum(&["quadratic_bezier"])),
                ("start", def_ref("screen_point")),
                ("control", def_ref("screen_point")),
                ("end", def_ref("screen_point")),
            ]),
        ]
    });
    let mut action_variants = vec![
        strict_object(vec![
            ("action", string_enum(&["move_mouse"])),
            ("target", def_ref("action_target")),
        ]),
        strict_object(vec![
            ("action", string_enum(&["click"])),
            ("target", def_ref("action_target")),
            ("button", def_ref("mouse_button")),
        ]),
        strict_object(vec![
            ("action", string_enum(&["double_click"])),
            ("target", def_ref("action_target")),
        ]),
        strict_object(vec![
            ("action", string_enum(&["drag"])),
            ("button", def_ref("mouse_button")),
            ("points", array_of(def_ref("screen_point"))),
        ]),
        strict_object(vec![
            ("action", string_enum(&["scroll"])),
            ("target", nullable(def_ref("action_target"))),
            ("delta_x", int_type()),
            ("delta_y", int_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["mouse_hold"])),
            ("target", nullable(def_ref("action_target"))),
            ("button", def_ref("mouse_button")),
            ("down", bool_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["type_text"])),
            ("target", nullable(def_ref("action_target"))),
            ("text", str_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["press_key"])),
            ("keys", array_of(str_type())),
        ]),
        strict_object(vec![
            ("action", string_enum(&["key_hold"])),
            ("keys", array_of(str_type())),
            ("down", bool_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["focus_window"])),
            ("window", int_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["window_arrange"])),
            ("window", int_type()),
            (
                "mode",
                string_enum(&[
                    "minimize",
                    "maximize",
                    "restore",
                    "snap_left",
                    "snap_right",
                    "snap_top",
                    "snap_bottom",
                    "center",
                ]),
            ),
        ]),
        strict_object(vec![
            ("action", string_enum(&["invoke_control"])),
            ("target", def_ref("ui_target_ref")),
        ]),
        strict_object(vec![
            ("action", string_enum(&["set_control_value"])),
            ("target", def_ref("ui_target_ref")),
            ("value", str_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["select_control_item"])),
            ("target", def_ref("ui_target_ref")),
        ]),
        strict_object(vec![
            ("action", string_enum(&["observe"])),
            ("window", nullable(int_type())),
            ("capture", bool_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["look_at_region"])),
            ("rect", def_ref("rect")),
        ]),
        strict_object(vec![
            ("action", string_enum(&["wait"])),
            ("duration_ms", int_type()),
        ]),
        strict_object(vec![
            ("action", string_enum(&["launch_app"])),
            ("executable", str_type()),
            ("args", array_of(str_type())),
            ("working_dir", nullable(str_type())),
        ]),
        strict_object(vec![("action", string_enum(&["clipboard_read"]))]),
        strict_object(vec![
            ("action", string_enum(&["clipboard_write"])),
            ("text", str_type()),
        ]),
    ];
    if flags.allows(ToolGateFlags::DRAW) {
        action_variants.push(strict_object(vec![
            ("action", string_enum(&["draw_canvas"])),
            ("canvas_rect", def_ref("rect")),
            ("preserve_aspect", bool_type()),
            ("strokes", array_of(def_ref("canvas_primitive"))),
        ]));
    }
    if flags.allows(ToolGateFlags::FS) {
        action_variants.extend([
            strict_object(vec![
                ("action", string_enum(&["fs_list"])),
                ("path", str_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["fs_read"])),
                ("path", str_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["fs_write"])),
                ("path", str_type()),
                ("content", str_type()),
                ("create_dirs", bool_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["fs_delete"])),
                ("path", str_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["fs_move"])),
                ("from", str_type()),
                ("to", str_type()),
                ("create_dirs", bool_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["fs_copy"])),
                ("from", str_type()),
                ("to", str_type()),
                ("create_dirs", bool_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["edit_file"])),
                ("path", str_type()),
                ("old_text", str_type()),
                ("new_text", str_type()),
                ("replace_all", bool_type()),
            ]),
        ]);
    }
    if flags.allows(ToolGateFlags::PROCESS) {
        action_variants.push(strict_object(vec![
            ("action", string_enum(&["run_process"])),
            ("executable", str_type()),
            ("args", array_of(str_type())),
            ("working_dir", nullable(str_type())),
        ]));
    }
    if flags.allows(ToolGateFlags::BROWSER) {
        action_variants.extend([
            strict_object(vec![
                ("action", string_enum(&["browser_navigate"])),
                ("endpoint_port", int_type()),
                ("target_id", nullable(str_type())),
                ("url", str_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["browser_extract"])),
                ("endpoint_port", int_type()),
                ("target_id", nullable(str_type())),
                ("selector", str_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["browser_click"])),
                ("endpoint_port", int_type()),
                ("target_id", nullable(str_type())),
                ("selector", str_type()),
            ]),
            strict_object(vec![
                ("action", string_enum(&["browser_type"])),
                ("endpoint_port", int_type()),
                ("target_id", nullable(str_type())),
                ("selector", str_type()),
                ("text", str_type()),
            ]),
        ]);
    }
    if flags.allows(ToolGateFlags::ANNOTATE) {
        let anchor_schema = json!({
            "anyOf": [
                strict_object(vec![("kind", string_enum(&["screen"]))]),
                strict_object(vec![
                    ("kind", string_enum(&["window"])),
                    ("window", int_type()),
                ]),
            ]
        });
        let spotlight_schema = strict_object(vec![
            (
                "cutouts",
                array_of(strict_object(vec![
                    ("rect", def_ref("rect")),
                    ("shape", string_enum(&["rounded_box", "circle"])),
                ])),
            ),
            ("dim_opacity_bps", nullable(int_type())),
        ]);
        action_variants.push(strict_object(vec![
            ("action", string_enum(&["annotate_screen"])),
            ("title", nullable(str_type())),
            ("message", nullable(str_type())),
            ("annotations", array_of(def_ref("screen_annotation"))),
            ("clear", bool_type()),
            ("mode", string_enum(&["replace", "upsert", "remove"])),
            ("layer", nullable(str_type())),
            ("ids", array_of(str_type())),
            ("ttl_ms", nullable(int_type())),
            ("anchor", anchor_schema),
            ("spotlight", nullable(spotlight_schema)),
            ("verify_overlay", bool_type()),
        ]));
    }
    let action_kind = json!({ "anyOf": action_variants });
    let verification = json!({
        "anyOf": [
            strict_object(vec![("type", string_enum(&["none"]))]),
            strict_object(vec![
                ("type", string_enum(&["window_active"])),
                ("window", int_type()),
            ]),
            strict_object(vec![
                ("type", string_enum(&["window_closed"])),
                ("window", int_type()),
            ]),
            strict_object(vec![
                ("type", string_enum(&["browser_tab_closed"])),
                ("endpoint_port", int_type()),
                ("target_id", str_type()),
            ]),
            strict_object(vec![
                ("type", string_enum(&["element_present"])),
                ("window", int_type()),
                ("query", def_ref("ui_query")),
            ]),
            strict_object(vec![
                ("type", string_enum(&["element_value_equals"])),
                ("target", def_ref("ui_target_ref")),
                ("expected", str_type()),
            ]),
            strict_object(vec![
                ("type", string_enum(&["file_exists"])),
                ("path", str_type()),
            ]),
            strict_object(vec![
                ("type", string_enum(&["assert_dom_change"])),
                ("endpoint_port", int_type()),
                ("target_id", nullable(str_type())),
            ]),
            strict_object(vec![
                ("type", string_enum(&["assert_screen_change"])),
                ("rect", nullable(def_ref("rect"))),
                ("min_change_ratio_bps", nullable(int_type())),
            ]),
            strict_object(vec![("type", string_enum(&["assert_focus_changed"]))]),
        ]
    });
    let action_step = strict_object(vec![
        ("id", int_type()),
        ("action", def_ref("action_kind")),
        ("timeout_ms", int_type()),
        ("verification", def_ref("verification")),
    ]);

    let mut defs = serde_json::Map::new();
    defs.insert("screen_point".to_string(), screen_point);
    defs.insert("window_point".to_string(), window_point);
    defs.insert("rect".to_string(), rect);
    defs.insert("mouse_button".to_string(), mouse_button);
    defs.insert("ui_query".to_string(), ui_query);
    defs.insert("ui_target_ref".to_string(), ui_target_ref);
    defs.insert("action_target".to_string(), action_target);
    if flags.allows(ToolGateFlags::ANNOTATE) {
        defs.insert("screen_annotation".to_string(), screen_annotation);
    }
    if flags.allows(ToolGateFlags::DRAW) {
        defs.insert("canvas_primitive".to_string(), canvas_primitive);
    }
    defs.insert("action_kind".to_string(), action_kind);
    defs.insert("verification".to_string(), verification);
    defs.insert("action_step".to_string(), action_step);
    Value::Object(defs)
}

fn with_action_defs(mut root: Value, flags: ToolGateFlags) -> Value {
    if let Value::Object(ref mut map) = root {
        map.insert("$defs".to_string(), action_defs(flags));
    }
    root
}

fn build_turn_plan_schema() -> Value {
    build_turn_plan_schema_gated(ToolGateFlags::ALL)
}

fn build_turn_plan_schema_gated(flags: ToolGateFlags) -> Value {
    // Emit `steps` FIRST so incremental SSE scanners can dispatch `steps[0]` while `steps[1..N]` stream.
    with_action_defs(
        strict_object(vec![
            ("steps", array_of(def_ref("action_step"))),
            ("done", bool_type()),
            ("summary", str_type()),
            ("display_text", nullable(str_type())),
            ("question", nullable(str_type())),
            ("needs_vision", bool_type()),
            ("blocked", bool_type()),
        ]),
        flags,
    )
}

fn build_agent_plan_schema() -> Value {
    with_action_defs(
        strict_object(vec![
            ("steps", array_of(def_ref("action_step"))),
            ("summary", str_type()),
        ]),
        ToolGateFlags::ALL,
    )
}

fn build_interpretation_schema() -> Value {
    strict_object(vec![
        ("summary", str_type()),
        ("needs_vision", bool_type()),
        ("target_candidates", array_of(str_type())),
    ])
}

fn build_recovery_plan_schema() -> Value {
    with_action_defs(
        strict_object(vec![
            ("replacement_steps", array_of(def_ref("action_step"))),
            ("should_retry", bool_type()),
            ("reason", str_type()),
        ]),
        ToolGateFlags::ALL,
    )
}

fn build_transcript_schema() -> Value {
    strict_object(vec![("transcript", str_type())])
}

/// Compile-time exhaustiveness guard ensuring schema stays synchronized with every core variant.
#[allow(dead_code)]
fn _assert_exhaustive_schema_coverage(
    action: &ActionKind,
    target: &ActionTarget,
    primitive: &CanvasPrimitive,
    verification: &VerificationSpec,
) {
    match action {
        ActionKind::MoveMouse { .. }
        | ActionKind::Click { .. }
        | ActionKind::DoubleClick { .. }
        | ActionKind::Drag { .. }
        | ActionKind::DrawCanvas { .. }
        | ActionKind::Scroll { .. }
        | ActionKind::MouseHold { .. }
        | ActionKind::TypeText { .. }
        | ActionKind::PressKey { .. }
        | ActionKind::KeyHold { .. }
        | ActionKind::FocusWindow { .. }
        | ActionKind::InvokeControl { .. }
        | ActionKind::SetControlValue { .. }
        | ActionKind::SelectControlItem { .. }
        | ActionKind::Observe { .. }
        | ActionKind::LookAtRegion { .. }
        | ActionKind::Wait { .. }
        | ActionKind::LaunchApp { .. }
        | ActionKind::FsList { .. }
        | ActionKind::FsRead { .. }
        | ActionKind::FsWrite { .. }
        | ActionKind::FsDelete { .. }
        | ActionKind::FsMove { .. }
        | ActionKind::FsCopy { .. }
        | ActionKind::EditFile { .. }
        | ActionKind::ClipboardRead
        | ActionKind::ClipboardWrite { .. }
        | ActionKind::WindowArrange { .. }
        | ActionKind::RunProcess { .. }
        | ActionKind::BrowserNavigate { .. }
        | ActionKind::BrowserExtract { .. }
        | ActionKind::BrowserClick { .. }
        | ActionKind::BrowserType { .. }
        | ActionKind::AnnotateScreen { .. } => {}
    }
    match target {
        ActionTarget::UiaElement(_)
        | ActionTarget::ScreenPoint(_)
        | ActionTarget::WindowPoint(_)
        | ActionTarget::WindowHandle(_)
        | ActionTarget::BrowserDom { .. }
        | ActionTarget::ElementId(_) => {}
    }
    match primitive {
        CanvasPrimitive::Line { .. }
        | CanvasPrimitive::Polyline { .. }
        | CanvasPrimitive::Spline { .. }
        | CanvasPrimitive::Circle { .. }
        | CanvasPrimitive::Ellipse { .. }
        | CanvasPrimitive::Arc { .. }
        | CanvasPrimitive::Rect { .. }
        | CanvasPrimitive::QuadraticBezier { .. } => {}
    }
    match verification {
        VerificationSpec::None
        | VerificationSpec::WindowActive { .. }
        | VerificationSpec::WindowClosed { .. }
        | VerificationSpec::BrowserTabClosed { .. }
        | VerificationSpec::ElementPresent { .. }
        | VerificationSpec::ElementValueEquals { .. }
        | VerificationSpec::FileExists { .. }
        | VerificationSpec::AssertDomChange { .. }
        | VerificationSpec::AssertScreenChange { .. }
        | VerificationSpec::AssertFocusChanged => {}
    }
}
