//! Strict JSON Schemas (`response_format: { type: "json_schema", strict: true }`)
//! for OpenAI and OpenAI-compatible structured outputs, cached statically for zero
//! per-request allocation and byte-identical server-side grammar/prefix caching.

use std::sync::OnceLock;

use seadive_core::{ActionKind, ActionTarget, CanvasPrimitive, VerificationSpec};
use serde_json::{Map, Value, json};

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

fn action_defs() -> Value {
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
        ("shape", string_enum(&["box", "circle", "arrow", "text"])),
        ("color", string_enum(&["cyan", "amber", "green", "red"])),
        ("rect", nullable(def_ref("rect"))),
        ("point", nullable(def_ref("screen_point"))),
        ("radius", nullable(int_type())),
        ("from", nullable(def_ref("screen_point"))),
        ("to", nullable(def_ref("screen_point"))),
        ("label", nullable(str_type())),
        ("step", nullable(int_type())),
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
    let action_kind = json!({
        "anyOf": [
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
                ("action", string_enum(&["draw_canvas"])),
                ("canvas_rect", def_ref("rect")),
                ("preserve_aspect", bool_type()),
                ("strokes", array_of(def_ref("canvas_primitive"))),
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
                ("action", string_enum(&["run_process"])),
                ("executable", str_type()),
                ("args", array_of(str_type())),
                ("working_dir", nullable(str_type())),
            ]),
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
            strict_object(vec![
                ("action", string_enum(&["annotate_screen"])),
                ("title", nullable(str_type())),
                ("message", nullable(str_type())),
                ("annotations", array_of(def_ref("screen_annotation"))),
                ("clear", bool_type()),
            ]),
        ]
    });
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

    json!({
        "screen_point": screen_point,
        "window_point": window_point,
        "rect": rect,
        "mouse_button": mouse_button,
        "ui_query": ui_query,
        "ui_target_ref": ui_target_ref,
        "action_target": action_target,
        "screen_annotation": screen_annotation,
        "canvas_primitive": canvas_primitive,
        "action_kind": action_kind,
        "verification": verification,
        "action_step": action_step,
    })
}

fn with_action_defs(mut root: Value) -> Value {
    if let Value::Object(ref mut map) = root {
        map.insert("$defs".to_string(), action_defs());
    }
    root
}

fn build_turn_plan_schema() -> Value {
    with_action_defs(strict_object(vec![
        ("done", bool_type()),
        ("summary", str_type()),
        ("display_text", nullable(str_type())),
        ("question", nullable(str_type())),
        ("needs_vision", bool_type()),
        ("blocked", bool_type()),
        ("steps", array_of(def_ref("action_step"))),
    ]))
}

fn build_agent_plan_schema() -> Value {
    with_action_defs(strict_object(vec![
        ("summary", str_type()),
        ("steps", array_of(def_ref("action_step"))),
    ]))
}

fn build_interpretation_schema() -> Value {
    strict_object(vec![
        ("summary", str_type()),
        ("needs_vision", bool_type()),
        ("target_candidates", array_of(str_type())),
    ])
}

fn build_recovery_plan_schema() -> Value {
    with_action_defs(strict_object(vec![
        ("should_retry", bool_type()),
        ("reason", str_type()),
        ("replacement_steps", array_of(def_ref("action_step"))),
    ]))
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
