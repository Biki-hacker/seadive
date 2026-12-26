//! Fast on-device NLP prompt preprocessing, Turn-0 intent routing, and pre-grounded target matching (`#![forbid(unsafe_code)]`).

use seadive_core::Rect;
use seadive_safety::redact_secrets;
use serde::{Deserialize, Serialize};

use crate::context::{CompactBrowserContext, CompactElement, CompactSomMark, CompactWindow};
use crate::som::UiSection;

const fn is_false(b: &bool) -> bool {
    !*b
}

const fn is_style_none(style: &AnnotationStyle) -> bool {
    matches!(style, AnnotationStyle::None)
}

/// Visual overlay style requested by the user's prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationStyle {
    #[default]
    None,
    HighlightTarget,
    NumberedSteps,
    CalloutText,
}

/// High-level generalized task classes extracted locally before observation or planning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskClass {
    Annotation,
    ClearOverlay,
    Drawing,
    AppLaunch,
    BrowserNav,
    WebSearch,
    WindowControl,
    CloseControl,
    SettingsOpen,
    FolderOpen,
    SystemKey,
    FileOps,
    ProcessOrShell,
    UiInteract,
    TextInput,
}

/// Spatial region hint extracted from natural-language phrasing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialRegion {
    TopBar,
    TopLeft,
    TopRight,
    LeftSidebar,
    MainContent,
    RightPanel,
    BottomBar,
    Toolbar,
    Modal,
    Taskbar,
    Desktop,
}

impl SpatialRegion {
    /// Returns the canonical section name matching [`UiSection::kind`] where applicable.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TopBar => "top_bar",
            Self::TopLeft => "top_left",
            Self::TopRight => "top_right",
            Self::LeftSidebar => "left_sidebar",
            Self::MainContent => "main_content",
            Self::RightPanel => "right_panel",
            Self::BottomBar => "bottom_bar",
            Self::Toolbar => "toolbar",
            Self::Modal => "modal",
            Self::Taskbar => "taskbar",
            Self::Desktop => "desktop",
        }
    }

    fn matches_section(self, section_kind: &str) -> bool {
        match self {
            Self::TopBar => section_kind == "top_bar" || section_kind == "toolbar",
            Self::TopLeft | Self::TopRight => {
                section_kind == "top_bar" || section_kind == "toolbar"
            }
            Self::LeftSidebar => section_kind == "left_sidebar",
            Self::MainContent => section_kind == "main_content",
            Self::RightPanel => section_kind == "right_panel",
            Self::BottomBar => section_kind == "bottom_bar",
            Self::Toolbar => section_kind == "toolbar" || section_kind == "top_bar",
            Self::Modal => section_kind == "modal",
            Self::Taskbar | Self::Desktop => false,
        }
    }

    fn matches_rect_in_window(self, rect: Rect, bounds: Rect) -> bool {
        let bw = bounds.width();
        let bh = bounds.height();
        if bw <= 0 || bh <= 0 || !rect.is_valid() {
            return false;
        }
        let cx = rect.left + rect.width() / 2 - bounds.left;
        let cy = rect.top + rect.height() / 2 - bounds.top;
        match self {
            Self::TopBar | Self::Toolbar => cy * 4 <= bh,
            Self::TopLeft => cy * 3 <= bh && cx * 2 <= bw,
            Self::TopRight => cy * 3 <= bh && cx * 2 >= bw,
            Self::LeftSidebar => cx * 3 <= bw,
            Self::RightPanel => cx * 3 >= bw * 2,
            Self::BottomBar | Self::Taskbar => cy * 4 >= bh * 3,
            Self::MainContent | Self::Modal => cx * 4 >= bw && cx * 4 <= bw * 3 && cy * 5 >= bh,
            Self::Desktop => false,
        }
    }
}

/// UI control type hint inferred from prompt wording (preserved instead of stripped away).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlTypeHint {
    Button,
    Edit,
    Tab,
    Link,
    Checkbox,
    Menu,
    Icon,
    List,
    ComboBox,
    Slider,
    Text,
}

impl ControlTypeHint {
    fn matches_uia_type(self, control_type_name: &str) -> bool {
        let lower = control_type_name.to_ascii_lowercase();
        match self {
            Self::Button => matches!(lower.as_str(), "button" | "splitbutton" | "radiobutton"),
            Self::Edit => matches!(lower.as_str(), "edit" | "document"),
            Self::Tab => lower == "tabitem" || lower == "tab",
            Self::Link => lower == "hyperlink",
            Self::Checkbox => matches!(lower.as_str(), "checkbox" | "radiobutton" | "button"),
            Self::Menu => matches!(lower.as_str(), "menuitem" | "menu" | "menubar"),
            Self::Icon => matches!(lower.as_str(), "button" | "image" | "listitem"),
            Self::List => matches!(lower.as_str(), "list" | "listitem" | "treeitem"),
            Self::ComboBox => lower == "combobox",
            Self::Slider => lower == "slider",
            Self::Text => lower == "text",
        }
    }

    fn matches_dom(self, tag: &str, role: &str, input_type: &str) -> bool {
        let t = tag.to_ascii_lowercase();
        let r = role.to_ascii_lowercase();
        let it = input_type.to_ascii_lowercase();
        match self {
            Self::Button => t == "button" || r == "button" || it == "submit" || it == "button",
            Self::Edit => {
                t == "textarea"
                    || r == "textbox"
                    || r == "searchbox"
                    || (t == "input"
                        && !matches!(it.as_str(), "checkbox" | "radio" | "submit" | "button"))
            }
            Self::Tab => r == "tab",
            Self::Link => t == "a" || r == "link",
            Self::Checkbox => it == "checkbox" || r == "checkbox" || r == "switch",
            Self::Menu => r == "menuitem" || r == "menu",
            Self::Icon => t == "button" || r == "button" || t == "svg" || t == "img",
            Self::List => t == "li" || r == "listitem" || r == "option",
            Self::ComboBox => t == "select" || r == "combobox",
            Self::Slider => it == "range" || r == "slider",
            Self::Text => matches!(t.as_str(), "p" | "span" | "h1" | "h2" | "h3" | "label"),
        }
    }
}

/// Reversible window-management shortcut actions safe for Turn-0 fast-path routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowControlKind {
    ShowDesktop,
    MinimizeAll,
    RestoreAll,
    MaximizeActive,
    MinimizeActive,
    SnapLeft,
    SnapRight,
    SwitchPrevious,
}

/// Zero-LLM Turn-0 deterministic fast-path intent for unambiguous single-intent reversible commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fast_path", rename_all = "snake_case")]
pub enum FastPathIntent {
    ClearOverlay,
    OpenSettings {
        page: String,
        uri: String,
    },
    OpenFolder {
        name: String,
        shell_target: String,
    },
    WebSearch {
        engine: String,
        query: String,
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mentioned_browser: Option<String>,
    },
    WindowControl {
        kind: WindowControlKind,
    },
    CloseTab,
    CloseWindow,
    CloseApp {
        app_query: String,
    },
    SystemKey {
        keys: Vec<String>,
        label: String,
    },
}

/// Observation budget plan computed at Turn 0 before touching UIA, CDP, or screen capture.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ObservationPlan {
    pub skip_observe: bool,
    pub windows_only: bool,
    pub need_uia: bool,
    pub need_cdp: bool,
    pub need_vision: bool,
    pub need_full_monitor: bool,
    pub need_desktop_icons: bool,
    pub need_start_apps: bool,
}

/// Structured target phrase keeping quoted, control-type, region, window-scope, and negation signals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetPhraseSpec {
    pub phrase: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub quoted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_hint: Option<ControlTypeHint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_hint: Option<SpatialRegion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_hint: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub negated: bool,
}

/// Resolved Start Menu / open window metadata surfaced to the planner in one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreResolvedApp {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aumid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<i64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub already_open: bool,
}

/// Resolved browser executable metadata surfaced to the planner in one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreResolvedBrowser {
    pub name: String,
    pub executable: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub supports_cdp: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_default: bool,
}

/// Candidate desktop/UI/DOM target pre-matched locally before calling a cloud model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreMatchedTarget {
    pub source: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub som_id: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    pub score: u32,
}

/// Browser / website intent extracted locally from the instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptBrowserIntent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mentioned_browser: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_hint: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub requires_browser: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub direct_open_only: bool,
}

/// Application launch/focus intent extracted locally from the instruction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptAppIntent {
    pub app_query: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pure_open_only: bool,
}

/// Pure-CPU Turn-0 prompt analysis (zero OS calls) reused across routing, observation, and grounding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptAnalysis {
    pub normalized_text: String,
    pub task_classes: Vec<TaskClass>,
    pub requires_annotation: bool,
    pub annotation_style: AnnotationStyle,
    pub is_clear_overlay: bool,
    pub requires_drawing: bool,
    pub prefers_vision_turn1: bool,
    pub app_intent: Option<PromptAppIntent>,
    pub browser_intent: Option<PromptBrowserIntent>,
    pub target_specs: Vec<TargetPhraseSpec>,
    pub target_phrases: Vec<String>,
    pub quoted_literals: Vec<String>,
    pub spatial_hints: Vec<SpatialRegion>,
    pub clauses: Vec<String>,
    pub required_tools: Vec<String>,
    pub forbidden_tools: Vec<String>,
    pub fast_path: Option<FastPathIntent>,
    pub is_negated: bool,
    pub has_close_intent: bool,
    pub bare_app_candidate: Option<String>,
    pub observation_plan: ObservationPlan,
}

/// Complete on-device NLP preprocessing summary attached to context & orchestrator policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptPreprocessResult {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_classes: Vec<TaskClass>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub requires_annotation: bool,
    #[serde(default, skip_serializing_if = "is_style_none")]
    pub annotation_style: AnnotationStyle,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_clear_overlay: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub requires_drawing: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_close_intent: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_negated: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub prefers_vision_turn1: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub suppress_vision_for_confident_uia: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_intent: Option<PromptAppIntent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_intent: Option<PromptBrowserIntent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_app: Option<PreResolvedApp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_browser: Option<PreResolvedBrowser>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub target_phrases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quoted_literals: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spatial_hints: Vec<SpatialRegion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clauses: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pre_matched_targets: Vec<PreMatchedTarget>,
}

const KNOWN_WEB_TLDS: &[&str] = &[
    "com", "org", "net", "io", "dev", "ai", "app", "edu", "gov", "co", "uk", "in", "de", "fr",
    "jp", "tv", "me", "xyz", "info", "wiki", "gg", "so", "ca", "au", "eu",
];

const LOCAL_FILE_EXTS: &[&str] = &[
    "txt", "md", "rs", "py", "js", "ts", "tsx", "jsx", "json", "toml", "yaml", "yml", "csv", "pdf",
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "png", "jpg", "jpeg", "gif", "bmp", "svg", "mp3",
    "mp4", "wav", "zip", "7z", "tar", "gz", "exe", "dll", "msi", "bat", "ps1", "sh", "log", "ini",
    "cfg", "xml", "html", "css", "sql", "db", "sqlite",
];

const BROWSER_MENTIONS: &[(&[&str], &str)] = &[
    (&["google", "chrome"], "chrome"),
    (&["microsoft", "edge"], "msedge"),
    (&["mozilla", "firefox"], "firefox"),
    (&["zen", "browser"], "zen"),
    (&["msedge"], "msedge"),
    (&["chrome"], "chrome"),
    (&["firefox"], "firefox"),
    (&["brave"], "brave"),
    (&["vivaldi"], "vivaldi"),
    (&["opera"], "opera"),
    (&["edge"], "msedge"),
    (&["arc"], "arc"),
    (&["zen"], "zen"),
];

const SETTINGS_PAGES: &[(&str, &str)] = &[
    ("windows update", "ms-settings:windowsupdate"),
    ("default apps", "ms-settings:defaultapps"),
    ("airplane mode", "ms-settings:network-airplanemode"),
    ("dark mode", "ms-settings:personalization-colors"),
    ("night light", "ms-settings:nightlight"),
    ("date and time", "ms-settings:dateandtime"),
    ("windows security", "ms-settings:windowsdefender"),
    ("wifi", "ms-settings:network-wifi"),
    ("wi fi", "ms-settings:network-wifi"),
    ("wireless", "ms-settings:network-wifi"),
    ("bluetooth", "ms-settings:bluetooth"),
    ("display", "ms-settings:display"),
    ("screen", "ms-settings:display"),
    ("brightness", "ms-settings:display"),
    ("sound", "ms-settings:sound"),
    ("audio", "ms-settings:sound"),
    ("volume", "ms-settings:sound"),
    ("battery", "ms-settings:batterysaver"),
    ("power", "ms-settings:powersleep"),
    ("storage", "ms-settings:storagesense"),
    ("update", "ms-settings:windowsupdate"),
    ("updates", "ms-settings:windowsupdate"),
    ("privacy", "ms-settings:privacy"),
    ("vpn", "ms-settings:network-vpn"),
    ("proxy", "ms-settings:network-proxy"),
    ("hotspot", "ms-settings:network-mobilehotspot"),
    ("network", "ms-settings:network-status"),
    ("ethernet", "ms-settings:network-ethernet"),
    ("keyboard", "ms-settings:keyboard"),
    ("mouse", "ms-settings:mousetouchpad"),
    ("touchpad", "ms-settings:devices-touchpad"),
    ("apps", "ms-settings:appsfeatures"),
    ("notifications", "ms-settings:notifications"),
    ("accessibility", "ms-settings:easeofaccess-display"),
    ("language", "ms-settings:regionlanguage"),
    ("time", "ms-settings:dateandtime"),
    ("date", "ms-settings:dateandtime"),
    ("wallpaper", "ms-settings:personalization-background"),
    ("background", "ms-settings:personalization-background"),
    ("theme", "ms-settings:themes"),
    ("colors", "ms-settings:colors"),
    ("taskbar", "ms-settings:taskbar"),
    ("microphone", "ms-settings:privacy-microphone"),
    ("camera", "ms-settings:privacy-webcam"),
    ("security", "ms-settings:windowsdefender"),
    ("defender", "ms-settings:windowsdefender"),
    ("printers", "ms-settings:printers"),
    ("printer", "ms-settings:printers"),
    ("accounts", "ms-settings:yourinfo"),
    ("account", "ms-settings:yourinfo"),
    ("about", "ms-settings:about"),
    ("system", "ms-settings:about"),
];

const KNOWN_FOLDERS: &[(&str, &str)] = &[
    ("downloads", "shell:Downloads"),
    ("download", "shell:Downloads"),
    ("desktop", "shell:Desktop"),
    ("documents", "shell:Personal"),
    ("document", "shell:Personal"),
    ("pictures", "shell:My Pictures"),
    ("photos", "shell:My Pictures"),
    ("music", "shell:My Music"),
    ("videos", "shell:My Video"),
    ("screenshots", "shell:Screenshots"),
];

fn synonym_group_id(tok: &str) -> Option<u8> {
    let bytes = tok.as_bytes();
    if bytes.is_empty() || bytes.len() > 14 {
        return None;
    }
    let mut buf = [0u8; 14];
    for (dst, &src) in buf[..bytes.len()].iter_mut().zip(bytes) {
        if !src.is_ascii() {
            return None;
        }
        *dst = src.to_ascii_lowercase();
    }
    match &buf[..bytes.len()] {
        b"settings" | b"setting" | b"preferences" | b"preference" | b"prefs" | b"options"
        | b"option" | b"config" | b"configuration" => Some(0),
        b"search" | b"find" | b"lookup" | b"query" | b"filter" => Some(1),
        b"close" | b"exit" | b"quit" | b"dismiss" => Some(2),
        b"delete" | b"remove" | b"trash" | b"erase" | b"discard" => Some(3),
        b"save" | b"export" | b"store" | b"keep" => Some(4),
        b"send" | b"submit" | b"post" | b"reply" => Some(5),
        b"login" | b"signin" | b"sign" | b"authenticate" => Some(6),
        b"signup" | b"register" | b"join" => Some(7),
        b"create" | b"new" | b"add" | b"compose" => Some(8),
        b"edit" | b"modify" | b"rename" | b"change" => Some(9),
        b"play" | b"resume" | b"start" => Some(10),
        b"pause" | b"halt" => Some(11),
        b"mute" | b"silence" | b"unmute" | b"volume" | b"sound" | b"audio" => Some(12),
        b"maximize" | b"fullscreen" | b"expand" => Some(13),
        b"minimize" | b"collapse" => Some(14),
        b"refresh" | b"reload" => Some(15),
        b"back" | b"previous" | b"prev" => Some(16),
        b"next" | b"forward" | b"continue" => Some(17),
        b"accept" | b"allow" | b"confirm" | b"ok" | b"yes" | b"apply" => Some(18),
        b"cancel" | b"decline" | b"deny" | b"no" => Some(19),
        b"copy" | b"duplicate" => Some(20),
        b"paste" | b"insert" => Some(21),
        b"download" | b"fetch" => Some(22),
        b"upload" | b"attach" => Some(23),
        b"help" | b"about" | b"support" => Some(24),
        b"home" | b"dashboard" => Some(25),
        _ => None,
    }
}

#[inline]
fn is_negation_word(tok: &str) -> bool {
    matches!(
        tok,
        "not"
            | "dont"
            | "don"
            | "never"
            | "without"
            | "no"
            | "skip"
            | "avoid"
            | "except"
            | "neither"
    )
}

#[inline]
fn token_has_preceding_negation(tokens: &[&str], idx: usize) -> bool {
    let start = idx.saturating_sub(3);
    for (pos, &tok) in tokens[start..idx].iter().enumerate() {
        if is_negation_word(tok) {
            // Allow "do not ..." / "don't ..." / "without ..." within 3 words; stop if clause broke earlier.
            if pos == 0
                && idx - start == 3
                && !matches!(tok, "not" | "dont" | "without" | "never" | "no")
            {
                continue;
            }
            return true;
        }
    }
    false
}

/// Tokenizes ASCII words from already-lowercased text into borrowed slices (zero per-token allocation).
fn split_alnum_slices<'a>(lower: &'a str, out: &mut Vec<&'a str>) {
    out.clear();
    let bytes = lower.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && !bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        if start < i {
            out.push(&lower[start..i]);
        }
    }
}

fn contains_token_phrase_slice(tokens: &[&str], phrase_words: &[&str]) -> bool {
    if phrase_words.is_empty() || tokens.len() < phrase_words.len() {
        return false;
    }
    tokens
        .windows(phrase_words.len())
        .any(|w| w == phrase_words)
}

fn find_token_phrase_index(tokens: &[&str], phrase_words: &[&str]) -> Option<usize> {
    if phrase_words.is_empty() || tokens.len() < phrase_words.len() {
        return None;
    }
    tokens
        .windows(phrase_words.len())
        .position(|w| w == phrase_words)
}

fn strip_polite_wrappers(instruction: &str) -> &str {
    let mut s = instruction.trim();
    const LEADING: &[&str] = &[
        "hey seadive",
        "seadive",
        "could you please",
        "would you please",
        "can you please",
        "will you please",
        "i want you to",
        "i need you to",
        "go ahead and",
        "could you",
        "would you",
        "can you",
        "will you",
        "help me",
        "please",
        "kindly",
        "just",
    ];
    for _ in 0..4 {
        let trimmed =
            s.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | '-'));
        let lower_prefix_len = trimmed.len().min(32);
        let mut head = [0u8; 32];
        let mut is_ascii_head = true;
        for (dst, &src) in head[..lower_prefix_len]
            .iter_mut()
            .zip(&trimmed.as_bytes()[..lower_prefix_len])
        {
            if !src.is_ascii() {
                is_ascii_head = false;
                break;
            }
            *dst = src.to_ascii_lowercase();
        }
        let head_str = if is_ascii_head {
            std::str::from_utf8(&head[..lower_prefix_len]).unwrap_or("")
        } else {
            ""
        };
        let mut stripped = false;
        for pfx in LEADING {
            if let Some(rest) = head_str.strip_prefix(pfx) {
                let boundary = rest.is_empty()
                    || rest
                        .starts_with(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | '-'));
                if boundary && pfx.len() < trimmed.len() {
                    s = trimmed[pfx.len()..].trim();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            s = trimmed;
            break;
        }
    }

    s = s.trim_end_matches(|c: char| c.is_whitespace() || matches!(c, '?' | '!' | '.'));
    const TRAILING: &[&str] = &[" for me", " please", " thanks", " thank you", " right now"];
    for _ in 0..3 {
        let mut stripped = false;
        let tail_len = s.len().min(16);
        let tail_start = s.len() - tail_len;
        if s.as_bytes()[tail_start..].is_ascii() {
            let mut tail = [0u8; 16];
            for (dst, &src) in tail[..tail_len].iter_mut().zip(&s.as_bytes()[tail_start..]) {
                *dst = src.to_ascii_lowercase();
            }
            let tail_str = std::str::from_utf8(&tail[..tail_len]).unwrap_or("");
            for sfx in TRAILING {
                if tail_str.ends_with(sfx) && s.len() > sfx.len() {
                    s = s[..s.len() - sfx.len()].trim_end();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    s
}

fn extract_quoted_literals(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let q = bytes[i];
        if q == b'"' || q == b'\'' {
            let prev_ok = i == 0
                || bytes[i - 1].is_ascii_whitespace()
                || matches!(bytes[i - 1], b'(' | b'[' | b':' | b'=' | b',');
            if prev_ok && let Some(rel_end) = text[i + 1..].find(q as char) {
                let inner = text[i + 1..i + 1 + rel_end].trim();
                if !inner.is_empty() && inner.len() <= 64 {
                    if !out.iter().any(|x: &String| x.eq_ignore_ascii_case(inner)) {
                        out.push(inner.to_string());
                    }
                    i += rel_end + 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn split_clauses(text: &str) -> Vec<String> {
    let lower = text.to_ascii_lowercase();
    let seps = [" and then ", " after that ", " then ", " -> ", ";", ", "];
    let mut cuts: Vec<(usize, usize)> = Vec::new();

    // Respect quotes so separators inside "..." stay intact.
    let bytes = lower.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == q {
                in_quote = None;
            }
            i += 1;
            continue;
        }
        if (b == b'"' || b == b'\'')
            && (i == 0 || bytes[i - 1].is_ascii_whitespace() || matches!(bytes[i - 1], b'(' | b'['))
        {
            in_quote = Some(b);
            i += 1;
            continue;
        }
        if !bytes[i].is_ascii() {
            i += lower[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let rest = &lower[i..];
        let mut matched = false;
        for sep in seps {
            if rest.starts_with(sep) {
                cuts.push((i, i + sep.len()));
                i += sep.len();
                matched = true;
                break;
            }
        }
        if !matched && rest.starts_with(" and ") {
            let after = rest[" and ".len()..].trim_start();
            let starts_action = [
                "open ",
                "launch ",
                "start ",
                "switch ",
                "focus ",
                "go ",
                "visit ",
                "navigate ",
                "search ",
                "google ",
                "click ",
                "double ",
                "type ",
                "press ",
                "write ",
                "create ",
                "delete ",
                "read ",
                "list ",
                "save ",
                "highlight ",
                "point ",
                "annotate ",
                "circle ",
                "box ",
                "put ",
                "draw ",
                "sketch ",
                "show ",
                "close ",
                "scroll ",
                "play ",
                "pause ",
                "check ",
                "find ",
                "extract ",
                "download ",
                "take ",
                "mute",
                "set ",
                "turn ",
                "enable ",
                "disable ",
                "select ",
                "copy ",
                "paste ",
            ]
            .iter()
            .any(|v| after.starts_with(v));
            if starts_action {
                cuts.push((i, i + " and ".len()));
                i += " and ".len();
                matched = true;
            }
        }
        if !matched {
            i += lower[i..].chars().next().map_or(1, char::len_utf8);
        }
    }

    let mut out = Vec::new();
    let mut start = 0usize;
    for (cut_start, cut_end) in cuts {
        let part = text[start..cut_start].trim();
        if !part.is_empty() {
            out.push(part.to_string());
        }
        start = cut_end;
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

fn detect_spatial_hints(lower: &str, tokens: &[&str]) -> Vec<SpatialRegion> {
    let mut hints = Vec::new();
    let mut push = |r: SpatialRegion| {
        if !hints.contains(&r) {
            hints.push(r);
        }
    };
    if lower.contains("top left") || lower.contains("top-left") || lower.contains("upper left") {
        push(SpatialRegion::TopLeft);
    }
    if lower.contains("top right") || lower.contains("top-right") || lower.contains("upper right") {
        push(SpatialRegion::TopRight);
    }
    if lower.contains("top bar")
        || lower.contains("header")
        || lower.contains("title bar")
        || lower.contains("address bar")
    {
        push(SpatialRegion::TopBar);
    }
    if lower.contains("toolbar") || lower.contains("ribbon") {
        push(SpatialRegion::Toolbar);
    }
    if lower.contains("left sidebar")
        || lower.contains("left panel")
        || lower.contains("left menu")
        || contains_token_phrase_slice(tokens, &["sidebar"])
    {
        push(SpatialRegion::LeftSidebar);
    }
    if lower.contains("right sidebar")
        || lower.contains("right panel")
        || lower.contains("inspector")
    {
        push(SpatialRegion::RightPanel);
    }
    if lower.contains("bottom bar") || lower.contains("status bar") || lower.contains("footer") {
        push(SpatialRegion::BottomBar);
    }
    if lower.contains("main content") || lower.contains("center") || lower.contains("middle") {
        push(SpatialRegion::MainContent);
    }
    if contains_token_phrase_slice(tokens, &["modal"])
        || contains_token_phrase_slice(tokens, &["dialog"])
        || contains_token_phrase_slice(tokens, &["popup"])
    {
        push(SpatialRegion::Modal);
    }
    if contains_token_phrase_slice(tokens, &["taskbar"])
        || lower.contains("system tray")
        || contains_token_phrase_slice(tokens, &["tray"])
    {
        push(SpatialRegion::Taskbar);
    }
    if contains_token_phrase_slice(tokens, &["desktop"])
        || contains_token_phrase_slice(tokens, &["recycle", "bin"])
    {
        push(SpatialRegion::Desktop);
    }
    hints
}

fn extract_trailing_region(raw: &str) -> (&str, Option<SpatialRegion>) {
    const SUFFIXES: &[(&str, SpatialRegion)] = &[
        (" in the top left", SpatialRegion::TopLeft),
        (" in the top right", SpatialRegion::TopRight),
        (" in the top bar", SpatialRegion::TopBar),
        (" in top bar", SpatialRegion::TopBar),
        (" on the top bar", SpatialRegion::TopBar),
        (" in the header", SpatialRegion::TopBar),
        (" in the toolbar", SpatialRegion::Toolbar),
        (" on the toolbar", SpatialRegion::Toolbar),
        (" in the left sidebar", SpatialRegion::LeftSidebar),
        (" on the left sidebar", SpatialRegion::LeftSidebar),
        (" in the sidebar", SpatialRegion::LeftSidebar),
        (" in the right panel", SpatialRegion::RightPanel),
        (" in the bottom bar", SpatialRegion::BottomBar),
        (" on the bottom bar", SpatialRegion::BottomBar),
        (" in the modal", SpatialRegion::Modal),
        (" in the dialog", SpatialRegion::Modal),
        (" on the taskbar", SpatialRegion::Taskbar),
        (" on taskbar", SpatialRegion::Taskbar),
        (" on the desktop", SpatialRegion::Desktop),
        (" on desktop", SpatialRegion::Desktop),
        (" on the screen", SpatialRegion::MainContent),
        (" on screen", SpatialRegion::MainContent),
        (" on my screen", SpatialRegion::MainContent),
    ];
    let lower = raw.to_ascii_lowercase();
    for &(sfx, region) in SUFFIXES {
        if lower.ends_with(sfx) {
            let trimmed = raw[..raw.len() - sfx.len()].trim();
            if !trimmed.is_empty() {
                let mapped = if sfx.contains("screen") {
                    None
                } else {
                    Some(region)
                };
                return (trimmed, mapped);
            }
        }
    }
    (raw, None)
}

fn extract_control_type_suffix(raw: &str) -> (&str, Option<ControlTypeHint>) {
    const SUFFIXES: &[(&str, ControlTypeHint)] = &[
        (" search box", ControlTypeHint::Edit),
        (" text box", ControlTypeHint::Edit),
        (" input box", ControlTypeHint::Edit),
        (" dropdown", ControlTypeHint::ComboBox),
        (" checkbox", ControlTypeHint::Checkbox),
        (" toggle", ControlTypeHint::Checkbox),
        (" textbox", ControlTypeHint::Edit),
        (" button", ControlTypeHint::Button),
        (" slider", ControlTypeHint::Slider),
        (" input", ControlTypeHint::Edit),
        (" field", ControlTypeHint::Edit),
        (" icon", ControlTypeHint::Icon),
        (" menu", ControlTypeHint::Menu),
        (" link", ControlTypeHint::Link),
        (" list", ControlTypeHint::List),
        (" tab", ControlTypeHint::Tab),
    ];
    let lower = raw.to_ascii_lowercase();
    for &(sfx, hint) in SUFFIXES {
        if lower.ends_with(sfx) {
            let trimmed = raw[..raw.len() - sfx.len()].trim();
            if !trimmed.is_empty() {
                return (trimmed, Some(hint));
            }
        }
    }
    (raw, None)
}

fn detect_clear_overlay_intent(lower: &str, tokens: &[&str], has_visual_show_cue: bool) -> bool {
    let has_clear_verb = tokens
        .iter()
        .any(|t| matches!(*t, "clear" | "remove" | "hide" | "dismiss"));
    let has_overlay_noun = tokens.iter().any(|t| {
        matches!(
            *t,
            "overlay"
                | "overlays"
                | "annotation"
                | "annotations"
                | "highlight"
                | "highlights"
                | "drawing"
                | "drawings"
                | "boxes"
                | "circles"
                | "marks"
        )
    });
    let has_control_noun = tokens.iter().any(|t| {
        matches!(
            *t,
            "button" | "icon" | "field" | "item" | "menu" | "tab" | "history" | "cache"
        )
    });
    if has_clear_verb && has_overlay_noun && !has_control_noun && !has_visual_show_cue {
        return true;
    }
    if has_visual_show_cue {
        return false;
    }
    let trimmed = lower.trim();
    matches!(
        trimmed,
        "clear" | "clear screen" | "hide overlay" | "dismiss" | "remove"
    )
}

fn extract_url_hint(instruction: &str) -> Option<String> {
    for raw_tok in instruction.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | '!' | '?'
            )
        });
        let tok = tok.trim_end_matches('.');
        if tok.is_empty() {
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        if (lower.starts_with("https://") || lower.starts_with("http://"))
            && tok.len() > "http://a".len()
        {
            return Some(tok.to_string());
        }
        if lower.starts_with("localhost:") || lower.starts_with("127.0.0.1:") {
            return Some(format!("http://{tok}"));
        }
        if lower.starts_with("www.") && tok.len() > 6 && tok[4..].contains('.') {
            return Some(format!("https://{tok}"));
        }
        if !tok.contains('\\') && !tok.contains('@') {
            let (host_port, _path) = tok.split_once('/').unwrap_or((tok, ""));
            if let Some((_, tld)) = host_port.rsplit_once('.') {
                let tld_l = tld.split(':').next().unwrap_or("").to_ascii_lowercase();
                if LOCAL_FILE_EXTS.contains(&tld_l.as_str()) {
                    continue;
                }
                let host_valid = host_port.split(':').next().is_some_and(|h| {
                    !h.is_empty()
                        && h.contains('.')
                        && h.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                });
                if host_valid && KNOWN_WEB_TLDS.contains(&tld_l.as_str()) {
                    return Some(format!("https://{tok}"));
                }
            }
        }
    }
    None
}

fn detect_mentioned_browser(tokens: &[&str]) -> Option<String> {
    for &(phrase, canonical) in BROWSER_MENTIONS {
        if contains_token_phrase_slice(tokens, phrase) {
            return Some(canonical.to_string());
        }
    }
    None
}

fn is_browser_word(phrase: &str) -> bool {
    matches!(
        phrase.trim().to_ascii_lowercase().as_str(),
        "browser"
            | "web browser"
            | "default browser"
            | "primary browser"
            | "chrome"
            | "google chrome"
            | "edge"
            | "msedge"
            | "microsoft edge"
            | "brave"
            | "firefox"
            | "mozilla firefox"
            | "opera"
            | "vivaldi"
            | "arc"
            | "zen"
    )
}

fn detect_file_or_shell_intent(lower: &str, tokens: &[&str]) -> (bool, bool) {
    let has_path = lower.contains(":\\") || lower.contains(":/") || lower.contains("~/");
    let has_local_ext = tokens
        .windows(2)
        .any(|w| !w[0].is_empty() && LOCAL_FILE_EXTS.contains(&w[1]))
        && lower.contains('.');
    let file_verb = tokens.iter().any(|t| {
        matches!(
            *t,
            "read"
                | "write"
                | "create"
                | "list"
                | "delete"
                | "remove"
                | "rename"
                | "move"
                | "copy"
                | "save"
                | "append"
                | "summarize"
                | "explain"
        )
    });
    let file_noun = tokens.iter().any(|t| {
        matches!(
            *t,
            "file"
                | "files"
                | "folder"
                | "folders"
                | "directory"
                | "dir"
                | "path"
                | "downloads"
                | "documents"
        )
    });
    let is_file = has_path || has_local_ext || (file_verb && file_noun);
    let is_shell = contains_token_phrase_slice(tokens, &["run", "command"])
        || contains_token_phrase_slice(tokens, &["execute", "command"])
        || tokens.iter().any(|t| {
            matches!(
                *t,
                "git" | "cargo" | "npm" | "powershell" | "terminal" | "cmd"
            )
        });
    (is_file, is_shell)
}

fn encode_query_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for &b in raw.trim().as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn strip_trailing_in_browser(raw: &str) -> (&str, Option<String>) {
    let lower = raw.to_ascii_lowercase();
    for &(sfx, canonical) in &[
        (" in google chrome", "chrome"),
        (" in microsoft edge", "msedge"),
        (" in mozilla firefox", "firefox"),
        (" in zen browser", "zen"),
        (" in chrome", "chrome"),
        (" in msedge", "msedge"),
        (" in edge", "msedge"),
        (" in brave", "brave"),
        (" in firefox", "firefox"),
        (" in vivaldi", "vivaldi"),
        (" in opera", "opera"),
        (" in arc", "arc"),
        (" in zen", "zen"),
    ] {
        if lower.ends_with(sfx) {
            let trimmed = raw[..raw.len() - sfx.len()].trim();
            if !trimmed.is_empty() {
                return (trimmed, Some(canonical.to_string()));
            }
        }
    }
    (raw, None)
}

fn detect_web_search_fast_path(cleaned: &str, single_clause: bool) -> Option<FastPathIntent> {
    if !single_clause {
        return None;
    }
    let (body, mentioned_browser) = strip_trailing_in_browser(cleaned);
    let lower = body.to_ascii_lowercase();

    let (engine, query, url_prefix) = if let Some(q) = lower.strip_prefix("google ") {
        let q_orig = body[body.len() - q.len()..].trim();
        ("google", q_orig, "https://www.google.com/search?q=")
    } else if let Some(pfx_len) = [
        "search the web for ",
        "search online for ",
        "search google for ",
        "look up ",
    ]
    .iter()
    .find_map(|p| lower.starts_with(p).then_some(p.len()))
    {
        let raw_q = body.get(pfx_len..).unwrap_or("").trim();
        let trimmed_q = if raw_q.len().checked_sub(7).is_some_and(|idx| {
            raw_q.is_char_boundary(idx) && raw_q[idx..].eq_ignore_ascii_case(" online")
        }) {
            raw_q[..raw_q.len() - 7].trim()
        } else {
            raw_q
        };
        ("google", trimmed_q, "https://www.google.com/search?q=")
    } else {
        let rest = lower.strip_prefix("search ")?;
        let rest_orig = body[body.len() - rest.len()..].trim();
        let rest_l = rest_orig.to_ascii_lowercase();
        let engines: &[(&str, &str, &str, &str)] = &[
            (
                "youtube",
                " on youtube",
                "youtube for ",
                "https://www.youtube.com/results?search_query=",
            ),
            (
                "github",
                " on github",
                "github for ",
                "https://github.com/search?q=",
            ),
            (
                "reddit",
                " on reddit",
                "reddit for ",
                "https://www.reddit.com/search/?q=",
            ),
            (
                "wikipedia",
                " on wikipedia",
                "wikipedia for ",
                "https://en.wikipedia.org/w/index.php?search=",
            ),
            (
                "google",
                " on google",
                "google for ",
                "https://www.google.com/search?q=",
            ),
        ];
        let mut hit = None;
        for &(eng, sfx, pfx, url_pfx) in engines {
            if rest_l.ends_with(sfx) {
                let q_str = rest_orig[..rest_orig.len() - sfx.len()].trim();
                hit = Some((eng, q_str, url_pfx));
                break;
            }
            if rest_l.starts_with(pfx) {
                let q_str = rest_orig[pfx.len()..].trim();
                hit = Some((eng, q_str, url_pfx));
                break;
            }
        }
        hit?
    };

    if query.is_empty() || query.len() > 200 {
        return None;
    }
    let encoded = encode_query_component(query);
    Some(FastPathIntent::WebSearch {
        engine: engine.to_string(),
        query: query.to_string(),
        url: format!("{url_prefix}{encoded}"),
        mentioned_browser,
    })
}

fn detect_settings_fast_path(lower: &str, single_clause: bool) -> Option<FastPathIntent> {
    if !single_clause || !lower.contains("setting") {
        return None;
    }
    let mut s = lower.trim();
    for pfx in ["open ", "launch ", "go to ", "show ", "bring up "] {
        if let Some(rest) = s.strip_prefix(pfx) {
            s = rest.trim();
            break;
        }
    }
    s = s.strip_prefix("the ").unwrap_or(s).trim();
    s = s.strip_prefix("windows ").unwrap_or(s).trim();
    if s == "settings" || s == "setting" {
        return Some(FastPathIntent::OpenSettings {
            page: "settings".to_string(),
            uri: "ms-settings:".to_string(),
        });
    }
    let page = s
        .strip_suffix(" settings")
        .or_else(|| s.strip_suffix(" setting"))
        .map(str::trim)?;
    let page_norm = page.replace('-', " ");
    for &(key, uri) in SETTINGS_PAGES {
        if page_norm == key {
            return Some(FastPathIntent::OpenSettings {
                page: key.to_string(),
                uri: uri.to_string(),
            });
        }
    }
    None
}

fn detect_folder_fast_path(lower: &str, single_clause: bool) -> Option<FastPathIntent> {
    if !single_clause {
        return None;
    }
    let mut s = lower.trim();
    let had_verb = ["open ", "go to ", "show ", "launch "]
        .iter()
        .find_map(|pfx| s.strip_prefix(pfx))
        .map(|rest| {
            s = rest.trim();
        })
        .is_some();
    if !had_verb {
        return None;
    }
    for pfx in ["the ", "my "] {
        s = s.strip_prefix(pfx).unwrap_or(s).trim();
    }
    s = s
        .strip_suffix(" folder")
        .or_else(|| s.strip_suffix(" directory"))
        .unwrap_or(s)
        .trim();
    for &(key, shell_target) in KNOWN_FOLDERS {
        if s == key {
            return Some(FastPathIntent::OpenFolder {
                name: key.to_string(),
                shell_target: shell_target.to_string(),
            });
        }
    }
    None
}

fn detect_window_or_system_key_fast_path(
    lower: &str,
    single_clause: bool,
) -> Option<FastPathIntent> {
    if !single_clause {
        return None;
    }
    let s = lower.trim();
    match s {
        "show desktop" | "show the desktop" | "hide all windows" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::ShowDesktop,
            });
        }
        "minimize all" | "minimize all windows" | "minimize everything" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::MinimizeAll,
            });
        }
        "restore all" | "restore all windows" | "unminimize all" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::RestoreAll,
            });
        }
        "maximize" | "maximize window" | "maximize this window" | "maximize active window" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::MaximizeActive,
            });
        }
        "minimize" | "minimize window" | "minimize this window" | "minimize active window" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::MinimizeActive,
            });
        }
        "snap left" | "snap window left" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::SnapLeft,
            });
        }
        "snap right" | "snap window right" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::SnapRight,
            });
        }
        "switch window" | "previous window" | "alt tab" => {
            return Some(FastPathIntent::WindowControl {
                kind: WindowControlKind::SwitchPrevious,
            });
        }
        _ => {}
    }

    let key_map: &[(&[&str], &[&str], &str)] = &[
        (
            &[
                "mute",
                "unmute",
                "toggle mute",
                "mute volume",
                "mute sound",
                "mute audio",
            ],
            &["mute"],
            "Toggled mute",
        ),
        (
            &[
                "volume up",
                "turn up volume",
                "turn up the volume",
                "increase volume",
                "louder",
            ],
            &["volume_up"],
            "Raised volume",
        ),
        (
            &[
                "volume down",
                "turn down volume",
                "turn down the volume",
                "decrease volume",
                "quieter",
                "lower volume",
            ],
            &["volume_down"],
            "Lowered volume",
        ),
        (
            &["next track", "next song", "skip track", "skip song"],
            &["next_track"],
            "Skipped to next track",
        ),
        (
            &["previous track", "prev track", "previous song", "last song"],
            &["prev_track"],
            "Went to previous track",
        ),
        (
            &["pause music", "resume music", "play pause", "toggle music"],
            &["play_pause"],
            "Toggled media playback",
        ),
        (
            &["stop music", "stop media"],
            &["media_stop"],
            "Stopped media playback",
        ),
        (
            &[
                "take screenshot",
                "take a screenshot",
                "snip screen",
                "screenshot",
            ],
            &["win", "shift", "s"],
            "Opened screenshot snip",
        ),
        (
            &["refresh", "refresh page", "reload", "reload page"],
            &["f5"],
            "Refreshed active view",
        ),
        (
            &["new tab", "open new tab", "open a new tab"],
            &["ctrl", "t"],
            "Opened a new tab",
        ),
        (
            &["reopen tab", "reopen closed tab"],
            &["ctrl", "shift", "t"],
            "Reopened closed tab",
        ),
        (
            &["open task manager", "task manager"],
            &["ctrl", "shift", "esc"],
            "Opened Task Manager",
        ),
        (
            &["emoji picker", "open emoji picker"],
            &["win", "."],
            "Opened emoji picker",
        ),
        (
            &[
                "clipboard history",
                "open clipboard history",
                "show clipboard",
            ],
            &["win", "v"],
            "Opened clipboard history",
        ),
        (&["go back"], &["browser_back"], "Navigated back"),
        (&["go forward"], &["browser_forward"], "Navigated forward"),
    ];
    for &(phrases, keys, label) in key_map {
        if phrases.contains(&s) {
            return Some(FastPathIntent::SystemKey {
                keys: keys.iter().map(|k| (*k).to_string()).collect(),
                label: label.to_string(),
            });
        }
    }
    None
}

fn has_leading_negation(lower: &str) -> bool {
    let s = lower.trim_start();
    [
        "don't ",
        "dont ",
        "do not ",
        "never ",
        "stop opening ",
        "cancel opening ",
        "avoid opening ",
        "don't open ",
        "dont open ",
        "do not open ",
    ]
    .iter()
    .any(|p| s.starts_with(p))
}

fn text_has_close_verb(lower: &str, tokens: &[&str]) -> bool {
    tokens.iter().any(|t| {
        matches!(
            *t,
            "close" | "closing" | "quit" | "exit" | "shut" | "shutdown" | "kill" | "terminate"
        )
    }) || lower.contains("turn off")
        || lower.contains("shut off")
        || lower.contains("shut down")
        || lower.contains("end task")
}

fn detect_close_fast_path(
    cleaned: &str,
    lower: &str,
    single_clause: bool,
    is_negated: bool,
) -> Option<FastPathIntent> {
    if !single_clause || is_negated || cleaned.trim_end().ends_with('?') {
        return None;
    }
    let s = lower.trim().trim_end_matches(['.', '!', ',', ';']).trim();

    if matches!(
        s,
        "close tab"
            | "close a tab"
            | "close this tab"
            | "close the tab"
            | "close current tab"
            | "close active tab"
            | "close browser tab"
            | "shut tab"
            | "shut this tab"
            | "turn off tab"
            | "close chrome tab"
            | "close edge tab"
            | "close firefox tab"
            | "close brave tab"
            | "close this chrome tab"
            | "close this edge tab"
            | "close this firefox tab"
            | "close this brave tab"
    ) {
        return Some(FastPathIntent::CloseTab);
    }

    if matches!(
        s,
        "close window"
            | "close this window"
            | "close the window"
            | "close active window"
            | "close current window"
            | "close app"
            | "close this app"
            | "close the app"
            | "quit this app"
            | "exit this app"
    ) {
        return Some(FastPathIntent::CloseWindow);
    }

    let verbs = [
        "turn off ",
        "shut off ",
        "shut down ",
        "terminate ",
        "close ",
        "quit ",
        "exit ",
        "shut ",
        "kill ",
    ];
    let rest_lower = verbs.iter().find_map(|v| s.strip_prefix(v))?.trim();
    if rest_lower.is_empty() {
        return None;
    }
    let offset = cleaned
        .trim()
        .trim_end_matches(['.', '!', ',', ';'])
        .trim()
        .len()
        .saturating_sub(rest_lower.len());
    let orig_trimmed = cleaned.trim().trim_end_matches(['.', '!', ',', ';']).trim();
    let mut candidate = orig_trimmed.get(offset..).unwrap_or(rest_lower).trim();
    loop {
        let prev = candidate;
        for pfx in [
            "the ",
            "my ",
            "this ",
            "that ",
            "app ",
            "application ",
            "program ",
            "window ",
        ] {
            if let Some(r) = candidate.to_ascii_lowercase().strip_prefix(pfx) {
                candidate = candidate[candidate.len() - r.len()..].trim();
            }
        }
        if candidate == prev {
            break;
        }
    }
    for sfx in [" app", " application", " program", " window"] {
        if let Some(r) = candidate.to_ascii_lowercase().strip_suffix(sfx) {
            candidate = candidate[..r.len()].trim();
        }
    }
    let cl = candidate.to_ascii_lowercase();
    if cl.is_empty()
        || cl.len() > 40
        || cl.contains("tab")
        || matches!(
            cl.as_str(),
            "pc" | "computer"
                | "laptop"
                | "system"
                | "machine"
                | "windows"
                | "device"
                | "wifi"
                | "wi fi"
                | "bluetooth"
                | "sound"
                | "audio"
                | "volume"
                | "mic"
                | "microphone"
                | "screen"
                | "display"
                | "dark mode"
                | "night light"
                | "airplane mode"
                | "hotspot"
                | "vpn"
                | "notifications"
                | "notification"
                | "overlay"
                | "annotation"
                | "annotations"
                | "hud"
                | "music"
                | "media"
                | "all"
                | "everything"
                | "it"
                | "this"
                | "that"
                | "them"
        )
    {
        return None;
    }
    // Reject OS power commands like "turn off the computer" or "close all windows".
    if cl.starts_with("all ") || cl.starts_with("my pc") || cl.starts_with("the pc") {
        return None;
    }
    Some(FastPathIntent::CloseApp {
        app_query: candidate.to_string(),
    })
}

fn extract_bare_app_candidate(
    cleaned: &str,
    single_clause: bool,
    is_negated: bool,
    has_close_intent: bool,
    browser_intent: Option<&PromptBrowserIntent>,
    app_intent: Option<&PromptAppIntent>,
    other_fast_path: bool,
) -> Option<String> {
    if !single_clause || is_negated || has_close_intent || other_fast_path || app_intent.is_some() {
        return None;
    }
    let trimmed = cleaned.trim().trim_end_matches(['.', '!', ',']).trim();
    if trimmed.is_empty()
        || trimmed.ends_with('?')
        || trimmed.len() < 2
        || trimmed.len() > 32
        || trimmed.contains('\\')
        || trimmed.contains('/')
        || trimmed.contains(':')
    {
        return None;
    }
    // Only allow bare browser names (no URL hints like "youtube.com" or action verbs).
    if let Some(br) = browser_intent
        && (br.url_hint.is_some() || br.mentioned_browser.is_none())
    {
        return None;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.is_empty() || words.len() > 3 {
        return None;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '+' | '.'))
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let first = words[0].to_ascii_lowercase();
    if matches!(
        first.as_str(),
        "type"
            | "click"
            | "double"
            | "right"
            | "press"
            | "scroll"
            | "read"
            | "write"
            | "send"
            | "check"
            | "find"
            | "list"
            | "show"
            | "get"
            | "set"
            | "run"
            | "open"
            | "launch"
            | "start"
            | "go"
            | "visit"
            | "navigate"
            | "search"
            | "google"
            | "draw"
            | "sketch"
            | "highlight"
            | "annotate"
            | "circle"
            | "point"
            | "explain"
            | "tell"
            | "ask"
            | "delete"
            | "remove"
            | "create"
            | "make"
            | "edit"
            | "rename"
            | "move"
            | "copy"
            | "paste"
            | "download"
            | "upload"
            | "play"
            | "pause"
            | "mute"
            | "focus"
            | "switch"
            | "drag"
            | "wait"
            | "take"
            | "turn"
            | "shut"
            | "kill"
            | "close"
            | "quit"
            | "exit"
            | "bring"
            | "put"
            | "look"
            | "install"
            | "uninstall"
            | "resize"
            | "snap"
            | "maximize"
            | "minimize"
            | "restore"
            | "refresh"
            | "reload"
            | "clear"
            | "dismiss"
            | "cancel"
            | "stop"
            | "resume"
            | "save"
            | "undo"
            | "redo"
            | "select"
            | "toggle"
    ) || words.iter().any(|w| {
        let wl = w.to_ascii_lowercase();
        matches!(
            wl.as_str(),
            "without" | "with" | "from" | "into" | "about" | "because" | "please" | "for"
        )
    }) {
        return None;
    }
    if lower
        .rsplit_once('.')
        .is_some_and(|(_, ext)| LOCAL_FILE_EXTS.contains(&ext) || KNOWN_WEB_TLDS.contains(&ext))
    {
        return None;
    }
    if matches!(
        lower.as_str(),
        "hi" | "hello"
            | "hey"
            | "thanks"
            | "thank you"
            | "ok"
            | "okay"
            | "yes"
            | "no"
            | "nope"
            | "sure"
            | "stop"
            | "pause"
            | "resume"
            | "cancel"
            | "abort"
            | "next"
            | "back"
            | "forward"
            | "help"
            | "undo"
            | "redo"
            | "copy"
            | "paste"
            | "cut"
            | "save"
            | "refresh"
            | "reload"
            | "mute"
            | "unmute"
            | "exit"
            | "quit"
            | "close"
            | "minimize"
            | "maximize"
            | "desktop"
            | "screenshot"
            | "settings"
            | "setting"
            | "tab"
            | "tabs"
            | "window"
            | "windows"
            | "file"
            | "folder"
            | "directory"
            | "browser"
            | "website"
            | "webpage"
            | "page"
            | "it"
            | "this"
            | "that"
            | "them"
            | "here"
            | "there"
            | "what"
            | "why"
            | "how"
            | "who"
            | "when"
            | "where"
    ) {
        return None;
    }
    Some(trimmed.to_string())
}

fn extract_browser_intent(
    instruction: &str,
    tokens: &[&str],
    has_web_search: bool,
    has_followup: bool,
    is_negated: bool,
    has_close_intent: bool,
) -> Option<PromptBrowserIntent> {
    let mentioned_browser = detect_mentioned_browser(tokens);
    let url_hint = extract_url_hint(instruction);
    let has_web_phrase = has_web_search
        || contains_token_phrase_slice(tokens, &["website"])
        || contains_token_phrase_slice(tokens, &["webpage"])
        || contains_token_phrase_slice(tokens, &["web", "page"])
        || contains_token_phrase_slice(tokens, &["web", "browser"])
        || contains_token_phrase_slice(tokens, &["default", "browser"])
        || contains_token_phrase_slice(tokens, &["primary", "browser"])
        || contains_token_phrase_slice(tokens, &["open", "browser"])
        || contains_token_phrase_slice(tokens, &["launch", "browser"])
        || contains_token_phrase_slice(tokens, &["search", "online"])
        || contains_token_phrase_slice(tokens, &["search", "the", "web"])
        || contains_token_phrase_slice(tokens, &["look", "up", "online"])
        || contains_token_phrase_slice(tokens, &["google"]);

    let requires_browser = mentioned_browser.is_some() || url_hint.is_some() || has_web_phrase;
    if !requires_browser {
        return None;
    }

    let action_followups = [
        "and",
        "then",
        "search",
        "click",
        "play",
        "pause",
        "scroll",
        "fill",
        "type",
        "check",
        "find",
        "read",
        "extract",
        "download",
        "watch",
        "annotate",
        "highlight",
    ];
    let has_action_followup = has_followup || tokens.iter().any(|t| action_followups.contains(t));
    let direct_open_only = !is_negated
        && !has_close_intent
        && !has_action_followup
        && (tokens.first().is_some_and(|t| {
            matches!(
                *t,
                "open" | "launch" | "start" | "go" | "visit" | "navigate"
            )
        }) || contains_token_phrase_slice(tokens, &["go", "to"]));

    Some(PromptBrowserIntent {
        mentioned_browser,
        url_hint,
        requires_browser,
        direct_open_only,
    })
}

fn extract_app_intent(
    cleaned_instruction: &str,
    browser_intent: Option<&PromptBrowserIntent>,
    other_fast_path: bool,
) -> Option<PromptAppIntent> {
    if other_fast_path {
        return None;
    }
    let trimmed = cleaned_instruction.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let lead_verbs = [
        "open ",
        "launch ",
        "start ",
        "switch to ",
        "focus ",
        "bring up ",
    ];
    let mut after_verb: Option<&str> = None;
    for verb in lead_verbs {
        if let Some(rest) = lower.strip_prefix(verb) {
            let offset = trimmed.len().saturating_sub(rest.len());
            after_verb = trimmed.get(offset..);
            break;
        }
    }
    let rest = after_verb?.trim();
    if rest.is_empty() {
        return None;
    }

    let rest_lower = rest.to_ascii_lowercase();
    let mut end_idx = rest.len();
    for sep in [" and ", " then ", " to ", " for ", " with ", ",", ";", "."] {
        if let Some(pos) = rest_lower.find(sep) {
            if sep == "." && !rest[pos..].starts_with(". ") && pos + 1 < rest.len() {
                continue;
            }
            end_idx = end_idx.min(pos);
        }
    }
    let mut candidate = rest[..end_idx].trim();
    for pfx in ["the ", "app "] {
        if let Some(r) = candidate.to_ascii_lowercase().strip_prefix(pfx) {
            candidate = candidate[candidate.len() - r.len()..].trim();
        }
    }
    if candidate.to_ascii_lowercase().ends_with(" app") && candidate.len() > 4 {
        candidate = candidate[..candidate.len() - 4].trim();
    }
    if candidate.is_empty() {
        return None;
    }
    let pure_open_only = end_idx == rest.len();

    let cand_lower = candidate.to_ascii_lowercase();
    if is_browser_word(&cand_lower) {
        return None;
    }
    if browser_intent.and_then(|b| b.url_hint.as_deref()).is_some()
        && extract_url_hint(candidate).is_some()
    {
        return None;
    }
    if cand_lower.contains('\\')
        || cand_lower.contains('/')
        || matches!(
            cand_lower.as_str(),
            "file"
                | "folder"
                | "directory"
                | "website"
                | "webpage"
                | "page"
                | "tab"
                | "url"
                | "settings"
                | "setting"
                | "downloads"
                | "desktop"
                | "documents"
                | "pictures"
                | "music"
                | "videos"
                | "screenshots"
                | "window"
                | "this window"
        )
        || cand_lower
            .rsplit_once('.')
            .is_some_and(|(_, ext)| LOCAL_FILE_EXTS.contains(&ext))
    {
        return None;
    }

    Some(PromptAppIntent {
        app_query: candidate.to_string(),
        pure_open_only,
    })
}

fn clean_target_spec(raw: &str, quoted: bool) -> Option<TargetPhraseSpec> {
    let mut s = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '.' | ',' | '?' | '!'));
    if s.is_empty() {
        return None;
    }

    let (no_region, region_hint) = extract_trailing_region(s);
    s = no_region;

    // Extract optional scope window ("Save in Notepad").
    let mut window_hint: Option<String> = None;
    if !quoted {
        let sl = s.to_ascii_lowercase();
        if let Some(in_pos) = sl.rfind(" in ") {
            let scope = s[in_pos + 4..].trim();
            let scope_l = scope.to_ascii_lowercase();
            let scope_is_region = matches!(
                scope_l.as_str(),
                "the top" | "top" | "the corner" | "the middle" | "the center" | "this window"
            );
            if !scope.is_empty() && scope.len() <= 32 && !scope_is_region {
                window_hint = Some(scope.trim_start_matches("the ").to_string());
                s = s[..in_pos].trim();
            }
        }
    }

    for prefix in ["the ", "a ", "an ", "my ", "that ", "this "] {
        if let Some(rest) = s.to_ascii_lowercase().strip_prefix(prefix) {
            s = s[s.len() - rest.len()..].trim();
        }
    }
    let (no_type, type_hint) = extract_control_type_suffix(s);
    s = no_type.trim_matches(|c: char| matches!(c, '"' | '\'' | ' '));

    if s.is_empty()
        || s.len() > 64
        || matches!(
            s.to_ascii_lowercase().as_str(),
            "it" | "this" | "that" | "them"
        )
    {
        return None;
    }

    Some(TargetPhraseSpec {
        phrase: s.to_string(),
        quoted,
        type_hint,
        region_hint,
        window_hint,
        negated: false,
    })
}

fn extract_target_specs(instruction: &str, quoted_literals: &[String]) -> Vec<TargetPhraseSpec> {
    let lower = instruction.to_ascii_lowercase();
    let markers = [
        "point out ",
        "point to ",
        "circle around ",
        "circle ",
        "box around ",
        "highlight ",
        "annotate ",
        "double click on ",
        "double click ",
        "click on ",
        "click ",
        "press ",
        "select ",
        "toggle ",
        "focus on ",
        "steps to ",
        "where is ",
        "show me where ",
        "show on the screen ",
        "show on screen ",
    ];

    let mut out: Vec<TargetPhraseSpec> = Vec::new();
    let mut push_unique = |spec: TargetPhraseSpec| {
        if let Some(existing) = out
            .iter_mut()
            .find(|e| e.phrase.eq_ignore_ascii_case(&spec.phrase))
        {
            existing.quoted |= spec.quoted;
            if existing.type_hint.is_none() {
                existing.type_hint = spec.type_hint;
            }
            if existing.region_hint.is_none() {
                existing.region_hint = spec.region_hint;
            }
            if existing.window_hint.is_none() {
                existing.window_hint = spec.window_hint;
            }
        } else {
            out.push(spec);
        }
    };

    for marker in markers {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(marker) {
            let match_pos = search_from + rel;
            let start = match_pos + marker.len();
            if match_pos > 0 && lower.as_bytes()[match_pos - 1].is_ascii_alphanumeric() {
                search_from = start;
                continue;
            }
            // Skip targets introduced by a negated cue ("don't highlight X").
            let before = lower[..match_pos].trim_end();
            let is_neg = before.ends_with("don't")
                || before.ends_with("dont")
                || before.ends_with("do not")
                || before.ends_with("without")
                || before.ends_with("never")
                || before.ends_with("skip")
                || before.ends_with("avoid");
            let tail = &instruction[start..];
            let tail_l = &lower[start..];
            let mut end = tail.len();
            for stop in [" and ", " then ", " with ", " using ", ",", ";", "."] {
                if let Some(p) = tail_l.find(stop) {
                    end = end.min(p);
                }
            }
            let mut piece = tail[..end].trim();
            if let Some(pos) = piece.to_ascii_lowercase().find(" is ")
                && pos < 16
            {
                piece = &piece[pos + 4..];
            }
            let was_quoted = (piece.starts_with('"') && piece.ends_with('"'))
                || (piece.starts_with('\'') && piece.ends_with('\''));
            let visual_marker = matches!(
                marker,
                "highlight "
                    | "annotate "
                    | "circle "
                    | "circle around "
                    | "box around "
                    | "point out "
                    | "point to "
            );
            let keep_for_pronoun_ref = visual_marker && lower[end + start..].contains(" it");
            if (!is_neg || keep_for_pronoun_ref)
                && let Some(spec) = clean_target_spec(piece, was_quoted)
            {
                push_unique(spec);
            }
            search_from = start;
        }
    }

    // Include standalone quoted literals (e.g. Click the "Settings" button in the top bar).
    for lit in quoted_literals {
        if let Some(spec) = clean_target_spec(lit, true) {
            push_unique(spec);
        }
    }

    // Enrich any un-typed quoted target if the immediately following word is a control type.
    for spec in &mut out {
        if spec.type_hint.is_none()
            && spec.quoted
            && let Some(pos) = lower.find(&spec.phrase.to_ascii_lowercase())
        {
            let after = lower[pos + spec.phrase.len()..].trim_start_matches(['"', '\'', ' ']);
            for &(word, hint) in &[
                ("search box", ControlTypeHint::Edit),
                ("text box", ControlTypeHint::Edit),
                ("button", ControlTypeHint::Button),
                ("icon", ControlTypeHint::Icon),
                ("checkbox", ControlTypeHint::Checkbox),
                ("toggle", ControlTypeHint::Checkbox),
                ("dropdown", ControlTypeHint::ComboBox),
                ("tab", ControlTypeHint::Tab),
                ("link", ControlTypeHint::Link),
                ("menu", ControlTypeHint::Menu),
                ("input", ControlTypeHint::Edit),
                ("field", ControlTypeHint::Edit),
                ("slider", ControlTypeHint::Slider),
            ] {
                if after.starts_with(word) {
                    spec.type_hint = Some(hint);
                    break;
                }
            }
        }
    }
    out
}

/// Runs pure-CPU Turn-0 NLP analysis on `instruction` with zero OS calls.
/// Call once per task and pass the returned [`PromptAnalysis`] into [`ground_prompt`]
/// and `build_compact_context_with_analysis` to avoid redundant parsing.
#[must_use]
pub fn analyze_prompt(instruction: &str) -> PromptAnalysis {
    let cleaned = strip_polite_wrappers(instruction);
    let lower = cleaned.to_ascii_lowercase();
    let mut tokens: Vec<&str> = Vec::with_capacity(24);
    split_alnum_slices(&lower, &mut tokens);

    let quoted_literals = extract_quoted_literals(cleaned);
    let clauses = split_clauses(cleaned);
    let single_clause = clauses.len() <= 1;
    let spatial_hints = detect_spatial_hints(&lower, &tokens);

    let has_explicit_canvas_app = [
        "in paint",
        "in ms paint",
        "in mspaint",
        "on paint",
        "using paint",
        "in excalidraw",
        "in figma",
        "in photoshop",
        "in gimp",
        "in krita",
        "in inkscape",
        "in draw.io",
        "in whiteboard",
        "on the canvas",
        "on canvas",
    ]
    .iter()
    .any(|p| lower.contains(p));
    let has_overlay_target_cue = [
        "around ",
        "on screen",
        "on the screen",
        "on my screen",
        "on desktop",
        "on the desktop",
        "on my desktop",
        "wallpaper",
        "on top of",
        "over my screen",
        "over the screen",
        "over the window",
        "over active window",
        "over my ",
        "overlay",
        "spotlight",
        "scoreboard",
        "annotate",
        "highlight",
        "point out",
        "point to",
        "callout",
    ]
    .iter()
    .any(|cue| lower.contains(cue));
    let has_pos_svg = tokens
        .iter()
        .enumerate()
        .any(|(idx, &t)| t == "svg" && !token_has_preceding_negation(&tokens, idx))
        && (!lower.contains(".svg")
            || lower.contains("on screen")
            || lower.contains("on the screen")
            || lower.contains("on my screen"));
    let has_any_pos_draw_verb = tokens
        .iter()
        .enumerate()
        .any(|(idx, &t)| t == "draw" && !token_has_preceding_negation(&tokens, idx));

    let has_canvas_word = !has_overlay_target_cue
        && tokens.iter().enumerate().any(|(idx, &t)| {
            matches!(
                t,
                "sketch" | "illustrate" | "doodle" | "diagram" | "drawing" | "whiteboard"
            ) && !token_has_preceding_negation(&tokens, idx)
        });
    // Bare "paint" usually refers to the MS Paint app ("Close MS Paint", "Open Paint");
    // only treat it as a drawing intent when used as a verb followed by an article/object.
    let has_paint_verb_phrase = [
        "paint a ",
        "paint an ",
        "paint the ",
        "paint some ",
        "paint my ",
    ]
    .iter()
    .any(|p| {
        lower.find(p).is_some_and(|pos| {
            if pos > 0 && lower.as_bytes()[pos - 1].is_ascii_alphanumeric() {
                return false;
            }
            let before = lower[..pos].trim_end();
            !(before.ends_with("don't")
                || before.ends_with("dont")
                || before.ends_with("do not")
                || before.ends_with("never")
                || before.ends_with("without"))
        })
    });
    let has_canvas_context = has_explicit_canvas_app || has_canvas_word || has_paint_verb_phrase;
    let has_pos_draw_phrase = ["draw a ", "draw an "].iter().any(|p| {
        lower.find(p).is_some_and(|pos| {
            if pos > 0 && lower.as_bytes()[pos - 1].is_ascii_alphanumeric() {
                return false;
            }
            let before = lower[..pos].trim_end();
            !(before.ends_with("don't")
                || before.ends_with("dont")
                || before.ends_with("do not")
                || before.ends_with("never")
                || before.ends_with("without"))
        })
    });

    // Check annotation phrases with preceding-negation awareness (do not hijack "text box"
    // UI controls or "draw a circle/box in Paint" canvas requests).
    let annotation_phrases: &[&[&str]] = &[
        &["annotate"],
        &["spotlight"],
        &["point", "out"],
        &["point", "to"],
        &["show", "on", "screen"],
        &["show", "on", "the", "screen"],
        &["show", "me", "where"],
        &["highlight"],
        &["callout"],
        &["numbered", "steps"],
        &["steps", "with", "numbers"],
        &["step", "by", "step", "on", "screen"],
        &["box", "around"],
        &["boxes", "around"],
        &["put", "a", "box"],
        &["draw", "a", "circle", "around"],
        &["circle", "around"],
        &["circles", "around"],
        &["circle", "the"],
        &["circles", "on"],
        &["arrow", "pointing"],
        &["arrows", "pointing"],
        &["scoreboard", "on", "screen"],
        &["diagram", "on", "screen"],
        &["flowchart", "on", "screen"],
        &["draw", "on", "screen"],
        &["draw", "on", "my", "screen"],
        &["draw", "on", "the", "screen"],
        &["draw", "over"],
    ];
    let has_draw_box = find_token_phrase_index(&tokens, &["draw", "a", "box"])
        .is_some_and(|idx| !token_has_preceding_negation(&tokens, idx))
        && (!has_canvas_context || has_overlay_target_cue);
    let has_draw_on_overlay = !has_explicit_canvas_app
        && has_any_pos_draw_verb
        && (has_overlay_target_cue || has_pos_svg);
    let has_pos_annotation_phrase = has_draw_box
        || has_draw_on_overlay
        || (!has_explicit_canvas_app && has_pos_svg)
        || annotation_phrases.iter().any(|p| {
            find_token_phrase_index(&tokens, p)
                .is_some_and(|idx| !token_has_preceding_negation(&tokens, idx))
        });
    let has_pos_circle = !has_explicit_canvas_app
        && tokens.iter().enumerate().any(|(idx, &t)| {
            matches!(t, "circle" | "circles")
                && !token_has_preceding_negation(&tokens, idx)
                && !has_canvas_context
                && (!has_pos_draw_phrase || has_overlay_target_cue)
        });
    let global_no_annotations = contains_token_phrase_slice(&tokens, &["without", "annotations"])
        || contains_token_phrase_slice(&tokens, &["without", "annotation"])
        || contains_token_phrase_slice(&tokens, &["no", "annotations"])
        || contains_token_phrase_slice(&tokens, &["no", "circles"]);
    let has_visual_show_cue =
        !global_no_annotations && (has_pos_annotation_phrase || has_pos_circle);

    let is_clear_overlay = detect_clear_overlay_intent(&lower, &tokens, has_visual_show_cue);
    let requires_annotation = !is_clear_overlay && has_visual_show_cue;

    let annotation_style = if !requires_annotation {
        AnnotationStyle::None
    } else if tokens
        .iter()
        .any(|t| matches!(*t, "number" | "numbers" | "numbered" | "steps"))
        || contains_token_phrase_slice(&tokens, &["step", "by", "step"])
    {
        AnnotationStyle::NumberedSteps
    } else if contains_token_phrase_slice(&tokens, &["text", "box"])
        || tokens
            .iter()
            .any(|t| matches!(*t, "callout" | "caption" | "label"))
    {
        AnnotationStyle::CalloutText
    } else {
        AnnotationStyle::HighlightTarget
    };

    let is_negated = single_clause && has_leading_negation(&lower);
    let has_close_intent = !is_negated && text_has_close_verb(&lower, &tokens);

    let requires_drawing = !is_clear_overlay
        && !requires_annotation
        && !global_no_annotations
        && !(has_close_intent && !has_pos_draw_phrase && !has_paint_verb_phrase)
        && (has_canvas_context || has_pos_draw_phrase);

    // Universal Turn-0 fast-path intents (strictly single-intent, reversible).
    let settings_fp =
        if !requires_annotation && !requires_drawing && !is_negated && !has_close_intent {
            detect_settings_fast_path(&lower, single_clause)
        } else {
            None
        };
    let close_fp = if !requires_annotation && !requires_drawing && settings_fp.is_none() {
        detect_close_fast_path(cleaned, &lower, single_clause, is_negated)
    } else {
        None
    };
    let win_or_key_fp = if !requires_annotation
        && !requires_drawing
        && settings_fp.is_none()
        && close_fp.is_none()
        && !is_negated
    {
        detect_window_or_system_key_fast_path(&lower, single_clause)
    } else {
        None
    };
    let folder_fp = if !requires_annotation
        && !requires_drawing
        && settings_fp.is_none()
        && close_fp.is_none()
        && win_or_key_fp.is_none()
        && !is_negated
        && !has_close_intent
    {
        detect_folder_fast_path(&lower, single_clause)
    } else {
        None
    };
    let web_search_fp = if !requires_annotation
        && !requires_drawing
        && settings_fp.is_none()
        && close_fp.is_none()
        && win_or_key_fp.is_none()
        && folder_fp.is_none()
        && !is_negated
        && !has_close_intent
    {
        detect_web_search_fast_path(cleaned, single_clause)
    } else {
        None
    };

    let fast_path = if is_clear_overlay {
        Some(FastPathIntent::ClearOverlay)
    } else {
        settings_fp
            .or(close_fp)
            .or(win_or_key_fp)
            .or(folder_fp)
            .or(web_search_fp)
    };

    let has_web_search = matches!(fast_path, Some(FastPathIntent::WebSearch { .. }));
    let browser_intent = if matches!(
        fast_path,
        Some(
            FastPathIntent::ClearOverlay
                | FastPathIntent::OpenSettings { .. }
                | FastPathIntent::OpenFolder { .. }
                | FastPathIntent::SystemKey { .. }
                | FastPathIntent::WindowControl { .. }
                | FastPathIntent::CloseTab
                | FastPathIntent::CloseWindow
                | FastPathIntent::CloseApp { .. }
        )
    ) {
        None
    } else {
        extract_browser_intent(
            cleaned,
            &tokens,
            has_web_search,
            !single_clause,
            is_negated,
            has_close_intent,
        )
    };

    let other_fp = matches!(
        fast_path,
        Some(
            FastPathIntent::ClearOverlay
                | FastPathIntent::OpenSettings { .. }
                | FastPathIntent::OpenFolder { .. }
                | FastPathIntent::SystemKey { .. }
                | FastPathIntent::WindowControl { .. }
                | FastPathIntent::CloseTab
                | FastPathIntent::CloseWindow
                | FastPathIntent::CloseApp { .. }
                | FastPathIntent::WebSearch { .. }
        )
    );
    let app_intent = if is_negated || has_close_intent {
        None
    } else {
        extract_app_intent(cleaned, browser_intent.as_ref(), other_fp)
    };
    let bare_app_candidate = extract_bare_app_candidate(
        cleaned,
        single_clause,
        is_negated,
        has_close_intent,
        browser_intent.as_ref(),
        app_intent.as_ref(),
        other_fp,
    );

    let (is_file, is_shell) = detect_file_or_shell_intent(&lower, &tokens);
    let is_type_intent = tokens
        .iter()
        .any(|t| matches!(*t, "type" | "enter" | "paste" | "fill"));
    let is_ui_click_intent = tokens.iter().any(|t| {
        matches!(
            *t,
            "click" | "press" | "select" | "toggle" | "check" | "scroll"
        )
    });

    let mut target_specs = extract_target_specs(cleaned, &quoted_literals);
    if let Some(app) = &app_intent
        && !target_specs
            .iter()
            .any(|p| p.phrase.eq_ignore_ascii_case(&app.app_query))
    {
        target_specs.push(TargetPhraseSpec {
            phrase: app.app_query.clone(),
            quoted: false,
            type_hint: None,
            region_hint: None,
            window_hint: None,
            negated: false,
        });
    }
    let target_phrases: Vec<String> = target_specs.iter().map(|s| s.phrase.clone()).collect();

    let mut task_classes = Vec::with_capacity(4);
    if is_clear_overlay {
        task_classes.push(TaskClass::ClearOverlay);
    }
    if requires_annotation {
        task_classes.push(TaskClass::Annotation);
    }
    if requires_drawing {
        task_classes.push(TaskClass::Drawing);
    }
    if matches!(fast_path, Some(FastPathIntent::OpenSettings { .. })) {
        task_classes.push(TaskClass::SettingsOpen);
    }
    if matches!(fast_path, Some(FastPathIntent::OpenFolder { .. })) {
        task_classes.push(TaskClass::FolderOpen);
    }
    if matches!(
        fast_path,
        Some(
            FastPathIntent::WindowControl { .. }
                | FastPathIntent::CloseTab
                | FastPathIntent::CloseWindow
                | FastPathIntent::CloseApp { .. }
        )
    ) {
        task_classes.push(
            if matches!(
                fast_path,
                Some(
                    FastPathIntent::CloseTab
                        | FastPathIntent::CloseWindow
                        | FastPathIntent::CloseApp { .. }
                )
            ) {
                TaskClass::CloseControl
            } else {
                TaskClass::WindowControl
            },
        );
    } else if has_close_intent {
        task_classes.push(TaskClass::CloseControl);
    }
    if matches!(fast_path, Some(FastPathIntent::SystemKey { .. })) {
        task_classes.push(TaskClass::SystemKey);
    }
    if has_web_search {
        task_classes.push(TaskClass::WebSearch);
    }
    if browser_intent.is_some() && !has_web_search {
        task_classes.push(TaskClass::BrowserNav);
    }
    if app_intent.is_some() {
        task_classes.push(TaskClass::AppLaunch);
    }
    if is_file && !requires_annotation && !requires_drawing {
        task_classes.push(TaskClass::FileOps);
    }
    if is_shell && !requires_annotation && !requires_drawing {
        task_classes.push(TaskClass::ProcessOrShell);
    }
    if is_ui_click_intent {
        task_classes.push(TaskClass::UiInteract);
    }
    if is_type_intent {
        task_classes.push(TaskClass::TextInput);
    }

    let mut required_tools = Vec::new();
    let mut forbidden_tools = Vec::new();
    if requires_annotation {
        required_tools.push("annotate_screen".to_string());
        forbidden_tools.push("draw_canvas".to_string());
    }
    if requires_drawing {
        required_tools.push("draw_canvas".to_string());
        forbidden_tools.push("annotate_screen".to_string());
    }
    if app_intent.is_some() {
        required_tools.push("launch_or_focus_app".to_string());
        if browser_intent.is_none() {
            forbidden_tools.push("launch_browser".to_string());
        }
    }
    if browser_intent.as_ref().is_some_and(|b| b.requires_browser) {
        required_tools.push("browser".to_string());
    }
    if is_file
        && !is_ui_click_intent
        && !requires_annotation
        && !requires_drawing
        && browser_intent.is_none()
    {
        required_tools.push("fs_tools".to_string());
    }

    let prefers_vision_turn1 = requires_annotation || requires_drawing;

    // Observation budget plan: skip sensors that cannot contribute to this prompt.
    let skip_observe = matches!(
        fast_path,
        Some(
            FastPathIntent::ClearOverlay
                | FastPathIntent::OpenSettings { .. }
                | FastPathIntent::OpenFolder { .. }
                | FastPathIntent::SystemKey { .. }
                | FastPathIntent::WindowControl { .. }
        )
    );
    let is_close_fp = matches!(
        fast_path,
        Some(
            FastPathIntent::CloseTab
                | FastPathIntent::CloseWindow
                | FastPathIntent::CloseApp { .. }
        )
    );
    let windows_only = !skip_observe
        && (is_close_fp
            || bare_app_candidate.is_some()
            || app_intent.as_ref().is_some_and(|a| a.pure_open_only)
            || browser_intent.as_ref().is_some_and(|b| b.direct_open_only)
            || has_web_search);
    let pure_file_or_shell = !requires_annotation
        && !requires_drawing
        && !is_ui_click_intent
        && !is_type_intent
        && browser_intent.is_none()
        && app_intent.is_none()
        && bare_app_candidate.is_none()
        && !is_close_fp
        && (is_file || is_shell);
    let need_desktop_icons = !skip_observe
        && !windows_only
        && (requires_annotation
            || spatial_hints.contains(&SpatialRegion::Desktop)
            || spatial_hints.contains(&SpatialRegion::Taskbar)
            || tokens
                .iter()
                .any(|t| matches!(*t, "icon" | "icons" | "shortcut" | "shortcuts")));
    let need_cdp = !skip_observe
        && ((!windows_only && !pure_file_or_shell)
            || browser_intent.is_some()
            || matches!(fast_path, Some(FastPathIntent::CloseTab)));
    let need_uia = !skip_observe && !windows_only;
    let need_vision = !skip_observe && !windows_only && !pure_file_or_shell;
    let need_full_monitor = need_desktop_icons;
    let need_start_apps = app_intent.is_some() || bare_app_candidate.is_some();

    PromptAnalysis {
        normalized_text: cleaned.to_string(),
        task_classes,
        requires_annotation,
        annotation_style,
        is_clear_overlay,
        requires_drawing,
        prefers_vision_turn1,
        app_intent,
        browser_intent,
        target_specs,
        target_phrases,
        quoted_literals,
        spatial_hints,
        clauses,
        required_tools,
        forbidden_tools,
        fast_path,
        is_negated,
        has_close_intent,
        bare_app_candidate,
        observation_plan: ObservationPlan {
            skip_observe,
            windows_only,
            need_uia,
            need_cdp,
            need_vision,
            need_full_monitor,
            need_desktop_icons,
            need_start_apps,
        },
    }
}

fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let nb = needle.as_bytes();
    if nb.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(nb.len())
        .any(|w| w.eq_ignore_ascii_case(nb))
}

fn build_sorted_bigrams(bytes: &[u8], out: &mut Vec<u16>) {
    out.clear();
    if bytes.len() < 2 {
        return;
    }
    out.reserve(bytes.len() - 1);
    for w in bytes.windows(2) {
        out.push((u16::from(w[0]) << 8) | u16::from(w[1]));
    }
    out.sort_unstable();
}

struct PrecomputedPhrase<'a> {
    raw: &'a str,
    alnum: Vec<u8>,
    tokens: Vec<&'a str>,
    syn_ids: Vec<Option<u8>>,
    bigrams: Vec<u16>,
    spec: &'a TargetPhraseSpec,
}

impl<'a> PrecomputedPhrase<'a> {
    fn new(spec: &'a TargetPhraseSpec) -> Self {
        let raw = spec.phrase.trim();
        let alnum: Vec<u8> = raw
            .bytes()
            .filter(u8::is_ascii_alphanumeric)
            .map(|b| b.to_ascii_lowercase())
            .collect();
        let tokens: Vec<&'a str> = raw
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|t| !t.is_empty())
            .collect();
        let syn_ids: Vec<Option<u8>> = tokens.iter().map(|t| synonym_group_id(t)).collect();
        let mut bigrams = Vec::new();
        build_sorted_bigrams(&alnum, &mut bigrams);
        Self {
            raw,
            alnum,
            tokens,
            syn_ids,
            bigrams,
            spec,
        }
    }

    fn score_label(
        &self,
        candidate: &str,
        cand_bigrams: &mut Vec<u16>,
        cand_alnum: &mut Vec<u8>,
    ) -> u32 {
        let c_trim = candidate.trim();
        if self.raw.is_empty() || c_trim.is_empty() {
            return 0;
        }
        if self.raw.eq_ignore_ascii_case(c_trim) {
            return 100;
        }

        // Token exact & synonym-normalized matching (zero heap allocs).
        if !self.tokens.is_empty() {
            let mut all_exact = true;
            let mut all_syn = true;
            for (i, pt) in self.tokens.iter().enumerate() {
                let mut exact_hit = false;
                let mut syn_hit = false;
                let p_syn = self.syn_ids[i];
                for ct in c_trim
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .filter(|t| !t.is_empty())
                {
                    if pt.eq_ignore_ascii_case(ct) {
                        exact_hit = true;
                        syn_hit = true;
                        break;
                    }
                    if !syn_hit
                        && let Some(pg) = p_syn
                        && synonym_group_id(ct) == Some(pg)
                    {
                        syn_hit = true;
                    }
                }
                if !exact_hit {
                    all_exact = false;
                }
                if !syn_hit {
                    all_syn = false;
                    break;
                }
            }
            if all_exact {
                return 90;
            }
            if all_syn {
                return 84;
            }
        }

        if contains_ascii_ignore_case(c_trim, self.raw)
            || contains_ascii_ignore_case(self.raw, c_trim)
        {
            return 78;
        }

        // Sorted-merge multiset Dice bigram similarity (O(N+M), zero per-call alloc after scratch reuse).
        cand_alnum.clear();
        cand_alnum.extend(
            c_trim
                .bytes()
                .filter(u8::is_ascii_alphanumeric)
                .map(|b| b.to_ascii_lowercase()),
        );
        if self.alnum.len() < 2 || cand_alnum.len() < 2 {
            return 0;
        }
        // Quick length-bound rejection: impossible to reach Dice >= 0.72 if sizes differ sharply.
        let a_bg = self.bigrams.len();
        let b_bg = cand_alnum.len() - 1;
        let min_len = a_bg.min(b_bg);
        if min_len * 200 < (a_bg + b_bg) * 72 {
            return 0;
        }
        build_sorted_bigrams(cand_alnum, cand_bigrams);
        let (mut i, mut j, mut hits) = (0usize, 0usize, 0usize);
        while i < self.bigrams.len() && j < cand_bigrams.len() {
            match self.bigrams[i].cmp(&cand_bigrams[j]) {
                std::cmp::Ordering::Equal => {
                    hits += 1;
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
            }
        }
        let sim = (2.0 * hits as f64) / ((a_bg + b_bg) as f64);
        if sim >= 0.72 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            return 60 + ((sim - 0.72) * 80.0).round() as u32;
        }
        0
    }
}

fn find_containing_region(rect: Rect, sections: &[UiSection]) -> Option<&str> {
    if !rect.is_valid() {
        return None;
    }
    let cx = rect.left + rect.width() / 2;
    let cy = rect.top + rect.height() / 2;
    sections
        .iter()
        .find(|s| s.rect.contains(cx, cy))
        .map(|s| s.kind.as_str())
}

fn apply_structural_bonus(
    mut score: u32,
    spec: &TargetPhraseSpec,
    global_spatial: &[SpatialRegion],
    type_match: bool,
    rect: Option<Rect>,
    section_kind: Option<&str>,
    bounds: Option<Rect>,
) -> u32 {
    if score < 70 {
        return score;
    }
    if spec.quoted {
        score = score.saturating_add(6);
    }
    if spec.type_hint.is_some() && type_match {
        score = score.saturating_add(12);
    }
    let target_regions: &[SpatialRegion] = if let Some(r) = &spec.region_hint {
        std::slice::from_ref(r)
    } else {
        global_spatial
    };
    if !target_regions.is_empty()
        && let Some(r) = rect
    {
        let matched = target_regions.iter().any(|reg| {
            section_kind.is_some_and(|sk| reg.matches_section(sk))
                || bounds.is_some_and(|b| reg.matches_rect_in_window(r, b))
        });
        if matched {
            score = score.saturating_add(12);
        }
    }
    score
}

pub(crate) fn score_element_with_instruction_tokens(
    inst_toks: &[&str],
    target_phrases: &[String],
    candidate_label: &str,
    is_interactive: bool,
) -> u32 {
    let mut best = if is_interactive { 10u32 } else { 0u32 };
    let clean = candidate_label.trim();
    if clean.is_empty() {
        return best;
    }
    if !target_phrases.is_empty() {
        let mut cand_alnum = Vec::new();
        let mut cand_bigrams = Vec::new();
        for phrase in target_phrases {
            let spec = TargetPhraseSpec {
                phrase: phrase.clone(),
                quoted: false,
                type_hint: None,
                region_hint: None,
                window_hint: None,
                negated: false,
            };
            let pre = PrecomputedPhrase::new(&spec);
            best = best.max(pre.score_label(clean, &mut cand_bigrams, &mut cand_alnum));
        }
    }
    let overlap = clean
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|ct| ct.len() >= 3 && inst_toks.iter().any(|it| it.eq_ignore_ascii_case(ct)))
        .count();
    if overlap > 0 {
        best = best.max(40 + u32::try_from(overlap * 15).unwrap_or(30));
    }
    best
}

/// Scores a UIA/DOM element label against the user instruction for prompt-relevance ranking.
#[must_use]
pub fn score_element_relevance(
    instruction: &str,
    target_phrases: &[String],
    candidate_label: &str,
    is_interactive: bool,
) -> u32 {
    let inst_toks: Vec<&str> = instruction
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    score_element_with_instruction_tokens(
        &inst_toks,
        target_phrases,
        candidate_label,
        is_interactive,
    )
}

/// Grounds a precomputed [`PromptAnalysis`] against observed windows, UIA elements, SoM marks,
/// browser DOM, desktop icons, and segmented UI sections without re-parsing the prompt string.
#[must_use]
pub fn ground_prompt(
    analysis: &PromptAnalysis,
    open_windows: &[CompactWindow],
    uia_elements: &[CompactElement],
    som_marks: &[CompactSomMark],
    browser: Option<&CompactBrowserContext>,
    desktop_icons: &[(&str, Rect)],
    sections: &[UiSection],
) -> PromptPreprocessResult {
    let active_win = open_windows
        .iter()
        .find(|w| w.is_foreground)
        .or_else(|| open_windows.first());
    let active_win_id = active_win.map(|w| w.id.0 as i64);
    let active_bounds = active_win.map(|w| w.rect);

    let precomputed: Vec<PrecomputedPhrase<'_>> = analysis
        .target_specs
        .iter()
        .map(PrecomputedPhrase::new)
        .collect();
    let mut cand_alnum = Vec::with_capacity(64);
    let mut cand_bigrams = Vec::with_capacity(64);
    let mut pre_matched_targets: Vec<PreMatchedTarget> = Vec::new();

    if !precomputed.is_empty() {
        for win in open_windows {
            let proc_stem = win
                .process_name
                .as_deref()
                .map(|p| p.trim_end_matches(".exe"))
                .unwrap_or("");
            let mut best = 0u32;
            for p in &precomputed {
                let s = p
                    .score_label(&win.title, &mut cand_bigrams, &mut cand_alnum)
                    .max(p.score_label(proc_stem, &mut cand_bigrams, &mut cand_alnum));
                best = best.max(s);
            }
            if best >= 70 {
                pre_matched_targets.push(PreMatchedTarget {
                    source: "window".to_string(),
                    label: redact_secrets(&win.title),
                    rect: Some(win.rect),
                    selector: None,
                    som_id: None,
                    window_id: Some(win.id.0 as i64),
                    automation_id: None,
                    control_type: None,
                    region: None,
                    score: best,
                });
            }
        }

        for el in uia_elements {
            if !el.is_enabled {
                continue;
            }
            let valid_rect = el.rect.is_valid().then_some(el.rect);
            let region = valid_rect.and_then(|r| find_containing_region(r, sections));
            let mut best = 0u32;
            for p in &precomputed {
                let base = p
                    .score_label(&el.name, &mut cand_bigrams, &mut cand_alnum)
                    .max(p.score_label(&el.automation_id, &mut cand_bigrams, &mut cand_alnum));
                let type_ok = p
                    .spec
                    .type_hint
                    .is_some_and(|h| h.matches_uia_type(&el.control_type_name));
                let boosted = apply_structural_bonus(
                    base,
                    p.spec,
                    &analysis.spatial_hints,
                    type_ok,
                    valid_rect,
                    region,
                    active_bounds,
                );
                best = best.max(boosted);
            }
            if best >= 70 {
                pre_matched_targets.push(PreMatchedTarget {
                    source: "uia".to_string(),
                    label: redact_secrets(&el.name),
                    rect: valid_rect,
                    selector: None,
                    som_id: None,
                    window_id: active_win_id,
                    automation_id: (!el.automation_id.is_empty()).then(|| el.automation_id.clone()),
                    control_type: (!el.control_type_name.is_empty())
                        .then(|| el.control_type_name.clone()),
                    region: region.map(str::to_string),
                    score: best,
                });
            }
        }

        for mark in som_marks {
            let valid_rect = mark.rect.is_valid().then_some(mark.rect);
            let region = valid_rect.and_then(|r| find_containing_region(r, sections));
            let mut best = 0u32;
            for p in &precomputed {
                let base = p.score_label(&mark.label, &mut cand_bigrams, &mut cand_alnum);
                let boosted = apply_structural_bonus(
                    base,
                    p.spec,
                    &analysis.spatial_hints,
                    false,
                    valid_rect,
                    region,
                    active_bounds,
                );
                best = best.max(boosted);
            }
            if best >= 70 {
                pre_matched_targets.push(PreMatchedTarget {
                    source: "som".to_string(),
                    label: redact_secrets(&mark.label),
                    rect: valid_rect,
                    selector: None,
                    som_id: Some(mark.id),
                    window_id: active_win_id,
                    automation_id: None,
                    control_type: None,
                    region: region.map(str::to_string),
                    score: best,
                });
            }
        }

        if let Some(br) = browser {
            for el in &br.elements {
                let mut best = 0u32;
                for p in &precomputed {
                    let base = p
                        .score_label(&el.label, &mut cand_bigrams, &mut cand_alnum)
                        .max(p.score_label(&el.text, &mut cand_bigrams, &mut cand_alnum));
                    let type_ok = p
                        .spec
                        .type_hint
                        .is_some_and(|h| h.matches_dom(&el.tag, &el.role, &el.input_type));
                    let boosted = apply_structural_bonus(
                        base,
                        p.spec,
                        &analysis.spatial_hints,
                        type_ok,
                        None,
                        None,
                        None,
                    );
                    best = best.max(boosted);
                }
                if best >= 70 {
                    let lbl = if !el.label.is_empty() {
                        &el.label
                    } else {
                        &el.text
                    };
                    pre_matched_targets.push(PreMatchedTarget {
                        source: "dom".to_string(),
                        label: redact_secrets(lbl),
                        rect: None,
                        selector: Some(el.selector.clone()),
                        som_id: None,
                        window_id: None,
                        automation_id: None,
                        control_type: (!el.role.is_empty())
                            .then(|| el.role.clone())
                            .or_else(|| (!el.tag.is_empty()).then(|| el.tag.clone())),
                        region: None,
                        score: best,
                    });
                }
            }
        }

        for &(icon_name, rect) in desktop_icons {
            let valid_rect = rect.is_valid().then_some(rect);
            let mut best = 0u32;
            for p in &precomputed {
                let base = p.score_label(icon_name, &mut cand_bigrams, &mut cand_alnum);
                let boosted = apply_structural_bonus(
                    base,
                    p.spec,
                    &analysis.spatial_hints,
                    p.spec.type_hint == Some(ControlTypeHint::Icon),
                    valid_rect,
                    Some("desktop"),
                    None,
                );
                best = best.max(boosted);
            }
            if best >= 70 {
                pre_matched_targets.push(PreMatchedTarget {
                    source: "desktop_icon".to_string(),
                    label: redact_secrets(icon_name),
                    rect: valid_rect,
                    selector: None,
                    som_id: None,
                    window_id: None,
                    automation_id: None,
                    control_type: Some("Icon".to_string()),
                    region: Some("desktop".to_string()),
                    score: best,
                });
            }
        }
    }

    // Merge matching `som_id` onto exact `uia` entries at the same rect, then sort and cap.
    let som_ids_by_rect: Vec<(Rect, usize)> = pre_matched_targets
        .iter()
        .filter_map(|m| (m.source == "som").then_some((m.rect?, m.som_id?)))
        .collect();
    for m in &mut pre_matched_targets {
        if m.source == "uia"
            && m.som_id.is_none()
            && let Some(r) = m.rect
            && let Some(&(_, sid)) = som_ids_by_rect.iter().find(|(sr, _)| *sr == r)
        {
            m.som_id = Some(sid);
        }
    }
    pre_matched_targets.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| source_rank(&a.source).cmp(&source_rank(&b.source)))
            .then_with(|| a.label.cmp(&b.label))
    });
    pre_matched_targets.dedup_by(|a, b| {
        (a.source == b.source && a.label == b.label && a.rect == b.rect && a.selector == b.selector)
            || (a.source == "som" && b.source == "uia" && a.rect.is_some() && a.rect == b.rect)
    });
    pre_matched_targets.truncate(12);

    let mut required_tools = analysis.required_tools.clone();
    if let Some(pos) = required_tools.iter().position(|t| t == "browser") {
        required_tools[pos] = if browser.is_some() {
            "browser_cdp".to_string()
        } else {
            "launch_browser".to_string()
        };
    }

    let suppress_vision_for_confident_uia = !analysis.prefers_vision_turn1
        && browser.is_none()
        && !analysis.target_phrases.is_empty()
        && pre_matched_targets
            .iter()
            .any(|m| m.source == "uia" && m.score >= 85 && m.rect.is_some());

    PromptPreprocessResult {
        task_classes: analysis.task_classes.clone(),
        requires_annotation: analysis.requires_annotation,
        annotation_style: analysis.annotation_style,
        is_clear_overlay: analysis.is_clear_overlay,
        requires_drawing: analysis.requires_drawing,
        has_close_intent: analysis.has_close_intent,
        is_negated: analysis.is_negated,
        prefers_vision_turn1: analysis.prefers_vision_turn1,
        suppress_vision_for_confident_uia,
        app_intent: analysis.app_intent.clone(),
        browser_intent: analysis.browser_intent.clone(),
        resolved_app: None,
        resolved_browser: None,
        target_phrases: analysis.target_phrases.clone(),
        quoted_literals: analysis.quoted_literals.clone(),
        spatial_hints: analysis.spatial_hints.clone(),
        clauses: if analysis.clauses.len() > 1 {
            analysis.clauses.clone()
        } else {
            Vec::new()
        },
        required_tools,
        forbidden_tools: analysis.forbidden_tools.clone(),
        pre_matched_targets,
    }
}

fn source_rank(source: &str) -> u8 {
    match source {
        "dom" => 0,
        "uia" => 1,
        "desktop_icon" => 2,
        "window" => 3,
        _ => 4,
    }
}

/// Runs fast deterministic NLP preprocessing on `instruction` against currently observed state.
#[must_use]
pub fn preprocess_prompt(
    instruction: &str,
    open_windows: &[CompactWindow],
    uia_elements: &[CompactElement],
    som_marks: &[CompactSomMark],
    browser: Option<&CompactBrowserContext>,
    desktop_icons: &[(&str, Rect)],
) -> PromptPreprocessResult {
    let analysis = analyze_prompt(instruction);
    ground_prompt(
        &analysis,
        open_windows,
        uia_elements,
        som_marks,
        browser,
        desktop_icons,
        &[],
    )
}
