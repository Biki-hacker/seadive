#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Instant;

use seadive_core::{Rect, ScreenPoint, WindowId, WindowInfo};
use seadive_intelligence::{
    AnnotationStyle, CompactBrowserContext, CompactBrowserElement, CompactElement, CompactSomMark,
    CompactWindow, ControlTypeHint, FastPathIntent, SpatialRegion, TaskClass, UiSection,
    WindowControlKind, analyze_prompt, ground_prompt, preprocess_prompt,
};

fn sample_window(id: u64, title: &str, proc_name: &str) -> CompactWindow {
    CompactWindow {
        id: WindowId(id as isize),
        title: title.to_string(),
        process_name: Some(proc_name.to_string()),
        rect: Rect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 800,
        },
        dpi: 96,
        is_minimized: false,
        is_foreground: true,
    }
}

#[test]
fn preprocess_detects_annotation_intents_and_enforces_annotate_screen() {
    let uia = vec![
        CompactElement {
            id: None,
            name: "Clear history".to_string(),
            automation_id: "clearBtn".to_string(),
            control_type: 50000,
            control_type_name: "Button".to_string(),
            rect: Rect {
                left: 100,
                top: 120,
                right: 220,
                bottom: 156,
            },
            is_enabled: true,
            has_focus: false,
            ..Default::default()
        },
        CompactElement {
            id: None,
            name: "Settings".to_string(),
            automation_id: "settingsBtn".to_string(),
            control_type: 50000,
            control_type_name: "Button".to_string(),
            rect: Rect {
                left: 1180,
                top: 40,
                right: 1220,
                bottom: 80,
            },
            is_enabled: true,
            has_focus: false,
            ..Default::default()
        },
    ];

    let res = preprocess_prompt(
        "Point out the Clear history button and put numbered steps to Settings",
        &[],
        &uia,
        &[],
        None,
        &[],
    );
    assert!(
        res.requires_annotation,
        "must not mistake 'Clear history' button for clear overlay"
    );
    assert!(!res.is_clear_overlay);
    assert!(!res.requires_drawing);
    assert_eq!(res.annotation_style, AnnotationStyle::NumberedSteps);
    assert!(res.prefers_vision_turn1);
    assert!(res.required_tools.iter().any(|t| t == "annotate_screen"));
    assert!(
        res.pre_matched_targets
            .iter()
            .any(|m| m.label == "Settings" && m.rect.is_some()),
        "expected Settings UIA element to be pre-matched: {:?}",
        res.pre_matched_targets
    );

    let circle_res = preprocess_prompt(
        "Draw a circle around Recycle Bin and show on the screen",
        &[],
        &[],
        &[],
        None,
        &[(
            "Recycle Bin",
            Rect {
                left: 20,
                top: 20,
                right: 90,
                bottom: 100,
            },
        )],
    );
    assert!(circle_res.requires_annotation);
    assert!(
        !circle_res.requires_drawing,
        "'draw a circle around X' is screen annotation, not canvas drawing"
    );
    assert!(
        circle_res
            .pre_matched_targets
            .iter()
            .any(|m| m.source == "desktop_icon" && m.label == "Recycle Bin")
    );

    let clear_res = preprocess_prompt("Clear the screen annotations", &[], &[], &[], None, &[]);
    assert!(clear_res.is_clear_overlay);
    assert!(!clear_res.requires_annotation);
}

#[test]
fn preprocess_extracts_app_browser_and_website_intents() {
    let open_only = preprocess_prompt("Open Calculator", &[], &[], &[], None, &[]);
    assert_eq!(
        open_only
            .app_intent
            .as_ref()
            .map(|a| (a.app_query.as_str(), a.pure_open_only)),
        Some(("Calculator", true))
    );
    assert!(open_only.browser_intent.is_none());

    let compound_app = preprocess_prompt(
        "Open Spotify and play lo-fi beats",
        &[sample_window(7, "Spotify Premium", "Spotify.exe")],
        &[],
        &[],
        None,
        &[],
    );
    assert_eq!(
        compound_app
            .app_intent
            .as_ref()
            .map(|a| (a.app_query.as_str(), a.pure_open_only)),
        Some(("Spotify", false))
    );
    assert!(
        compound_app
            .pre_matched_targets
            .iter()
            .any(|t| t.source == "window" && t.label.contains("Spotify"))
    );

    let web_implicit_browser = preprocess_prompt(
        "Go to youtube.com and search rust tutorials",
        &[],
        &[],
        &[],
        None,
        &[],
    );
    let br = web_implicit_browser
        .browser_intent
        .expect("should detect implicit browser/website intent");
    assert!(br.requires_browser);
    assert!(br.mentioned_browser.is_none());
    assert_eq!(br.url_hint.as_deref(), Some("https://youtube.com"));
    assert!(!br.direct_open_only);

    let web_explicit_browser =
        preprocess_prompt("Open github.com in Brave", &[], &[], &[], None, &[]);
    let br2 = web_explicit_browser
        .browser_intent
        .expect("should detect explicit browser + URL");
    assert_eq!(br2.mentioned_browser.as_deref(), Some("brave"));
    assert_eq!(br2.url_hint.as_deref(), Some("https://github.com"));
    assert!(br2.direct_open_only);

    // Local filename like notes.txt must NOT trigger website URL detection.
    let local_file = preprocess_prompt("Create notes.txt on Desktop", &[], &[], &[], None, &[]);
    assert!(local_file.browser_intent.is_none());
}

#[test]
fn preprocess_suppresses_vision_when_confident_uia_target_matches_without_visual_intent() {
    let uia = vec![CompactElement {
        id: None,
        name: "Save".to_string(),
        automation_id: "saveBtn".to_string(),
        control_type: 50000,
        control_type_name: "Button".to_string(),
        rect: Rect {
            left: 10,
            top: 20,
            right: 80,
            bottom: 50,
        },
        is_enabled: true,
        has_focus: false,
        ..Default::default()
    }];
    let som = vec![CompactSomMark {
        id: 1,
        source: "uia".to_string(),
        label: "Save".to_string(),
        rect: uia[0].rect,
        center: ScreenPoint { x: 45, y: 35 },
    }];
    let dom = CompactBrowserContext {
        port: 9222,
        target_id: "tab1".to_string(),
        title: "Docs".to_string(),
        url: "https://example.com".to_string(),
        page_state: None,
        elements: vec![CompactBrowserElement {
            id: None,
            selector: "#save".to_string(),
            tag: "button".to_string(),
            role: "button".to_string(),
            label: "Save".to_string(),
            text: "Save".to_string(),
            input_type: String::new(),
        }],
    };

    let uia_res = preprocess_prompt("Click the Save button", &[], &uia, &som, None, &[]);
    assert!(uia_res.suppress_vision_for_confident_uia);
    assert!(!uia_res.prefers_vision_turn1);

    let dom_res = preprocess_prompt("Click the Save button", &[], &[], &[], Some(&dom), &[]);
    assert!(
        dom_res
            .pre_matched_targets
            .iter()
            .any(|t| t.source == "dom" && t.selector.as_deref() == Some("#save"))
    );
    let _unused = WindowInfo {
        id: WindowId(1),
        pid: 1,
        process_name: None,
        title: String::new(),
        class_name: String::new(),
        rect: Rect::default(),
        client_rect: Rect::default(),
        dpi: 96,
        is_visible: true,
        is_minimized: false,
        is_foreground: false,
    };
}

#[test]
fn benchmark_preprocess_prompt_latency() {
    let windows: Vec<CompactWindow> = (0..12)
        .map(|i| {
            sample_window(
                i + 1,
                &format!("Workspace App {i} - Document.rs"),
                "code.exe",
            )
        })
        .collect();
    let uia: Vec<CompactElement> = (0..140)
        .map(|i| CompactElement {
            id: None,
            name: if i == 97 {
                "Save Changes".to_string()
            } else if i == 112 {
                "Settings".to_string()
            } else {
                format!("Toolbar Control Item {i}")
            },
            automation_id: format!("ctrl_{i}"),
            control_type: if i % 3 == 0 { 50000 } else { 50020 },
            control_type_name: if i % 3 == 0 { "Button" } else { "Text" }.to_string(),
            rect: Rect {
                left: (i * 25) % 1200,
                top: (i * 17) % 700,
                right: ((i * 25) % 1200) + 80,
                bottom: ((i * 17) % 700) + 32,
            },
            is_enabled: true,
            has_focus: i == 97,
            ..Default::default()
        })
        .collect();
    let som: Vec<CompactSomMark> = (0..48)
        .map(|i| CompactSomMark {
            id: i + 1,
            source: if i % 2 == 0 { "uia" } else { "ocr" }.to_string(),
            label: format!("Mark Label {i}"),
            rect: Rect {
                left: (i * 20) as i32,
                top: 40,
                right: (i * 20 + 60) as i32,
                bottom: 72,
            },
            center: ScreenPoint {
                x: (i * 20 + 30) as i32,
                y: 56,
            },
        })
        .collect();
    let dom = CompactBrowserContext {
        port: 9222,
        target_id: "tab1".to_string(),
        title: "GitHub".to_string(),
        url: "https://github.com/rust-lang/rust".to_string(),
        page_state: None,
        elements: (0..32)
            .map(|i| CompactBrowserElement {
                id: None,
                selector: format!("#el-{i}"),
                tag: "button".to_string(),
                role: "button".to_string(),
                label: if i == 19 {
                    "Search or jump to".to_string()
                } else {
                    format!("Action {i}")
                },
                text: format!("Action {i}"),
                input_type: String::new(),
            })
            .collect(),
    };
    let icons = [
        (
            "Recycle Bin",
            Rect {
                left: 20,
                top: 20,
                right: 90,
                bottom: 100,
            },
        ),
        (
            "Visual Studio Code",
            Rect {
                left: 20,
                top: 120,
                right: 90,
                bottom: 200,
            },
        ),
    ];
    let prompts = [
        "Please point out the Save Changes button and put numbered steps to Settings",
        "Go to youtube.com and search rust async tutorials",
        "Open Visual Studio Code and click Settings",
        "Draw a circle around Recycle Bin on the desktop",
        "Click the search box in GitHub and type tokio",
    ];

    let iters = 2000u32;
    let start = Instant::now();
    let mut hits = 0usize;
    for i in 0..iters {
        let p = prompts[(i as usize) % prompts.len()];
        let res = preprocess_prompt(p, &windows, &uia, &som, Some(&dom), &icons);
        hits += res.pre_matched_targets.len();
    }
    let elapsed = start.elapsed();
    let avg_us = elapsed.as_secs_f64() * 1_000_000.0 / f64::from(iters);
    eprintln!(
        "preprocess_bench: iters={iters} total_ms={:.2} avg_us={avg_us:.2} hits={hits}",
        elapsed.as_secs_f64() * 1000.0
    );
    assert!(hits > 0);
}

#[test]
fn analyze_strips_polite_wrappers_and_respects_negations() {
    let polite = analyze_prompt("Could you please open Calculator for me?");
    assert_eq!(
        polite
            .app_intent
            .as_ref()
            .map(|a| (a.app_query.as_str(), a.pure_open_only)),
        Some(("Calculator", true))
    );
    assert!(polite.observation_plan.windows_only);
    assert!(!polite.observation_plan.need_uia);
    assert!(!polite.observation_plan.need_cdp);
    assert!(!polite.observation_plan.need_vision);

    let negated = analyze_prompt("Don't highlight the Save button, just click it");
    assert!(!negated.requires_annotation);
    assert!(!negated.prefers_vision_turn1);
    assert!(
        !negated
            .required_tools
            .iter()
            .any(|t| t == "annotate_screen")
    );
    assert!(
        negated
            .target_specs
            .iter()
            .any(|s| s.phrase.eq_ignore_ascii_case("Save")
                && s.type_hint == Some(ControlTypeHint::Button)
                && !s.negated)
    );

    let without_ann = analyze_prompt("Explain Settings without annotations or circles");
    assert!(!without_ann.requires_annotation);
    assert!(!without_ann.requires_drawing);

    let negated_draw = analyze_prompt("Do not draw a circle around the icon, click it");
    assert!(!negated_draw.requires_annotation);
    assert!(!negated_draw.requires_drawing);
}

#[test]
fn analyze_extracts_fast_paths_for_universal_os_and_web_actions() {
    let clear = analyze_prompt("Please clear the annotations");
    assert!(matches!(
        clear.fast_path,
        Some(FastPathIntent::ClearOverlay)
    ));
    assert!(clear.observation_plan.skip_observe);

    let wifi = analyze_prompt("Open wifi settings");
    assert!(matches!(
        wifi.fast_path,
        Some(FastPathIntent::OpenSettings { ref uri, .. }) if uri == "ms-settings:network-wifi"
    ));
    assert!(wifi.observation_plan.skip_observe);

    let downloads = analyze_prompt("Open Downloads folder");
    assert!(matches!(
        downloads.fast_path,
        Some(FastPathIntent::OpenFolder { ref shell_target, .. }) if shell_target == "shell:Downloads"
    ));
    assert!(downloads.observation_plan.skip_observe);

    let yt = analyze_prompt("Search rust async tutorials on youtube");
    match yt.fast_path {
        Some(FastPathIntent::WebSearch {
            ref url,
            ref mentioned_browser,
            ..
        }) => {
            assert!(url.starts_with("https://www.youtube.com/results?search_query="));
            assert!(url.contains("rust+async+tutorials"));
            assert!(mentioned_browser.is_none());
        }
        other => panic!("expected WebSearch fast path, got {other:?}"),
    }

    let gh = analyze_prompt("Search tokio on github in Brave");
    match gh.fast_path {
        Some(FastPathIntent::WebSearch {
            ref url,
            ref mentioned_browser,
            ..
        }) => {
            assert!(url.starts_with("https://github.com/search?q=tokio"));
            assert_eq!(mentioned_browser.as_deref(), Some("brave"));
        }
        other => panic!("expected GitHub WebSearch fast path, got {other:?}"),
    }

    // Compound prompt must NOT collapse into a single fast-path.
    let compound = analyze_prompt("Search rust on youtube and highlight the first video");
    assert!(compound.fast_path.is_none());
    assert!(compound.requires_annotation);
    assert!(compound.clauses.len() >= 2);

    // Media key pure vs contextual.
    let mute = analyze_prompt("Mute");
    assert!(matches!(
        mute.fast_path,
        Some(FastPathIntent::SystemKey { .. })
    ));
    let contextual_pause = analyze_prompt("Pause the video on YouTube");
    assert!(contextual_pause.fast_path.is_none());

    // Reversible window control fast paths; close must NOT auto-dispatch.
    let show_desk = analyze_prompt("Show desktop");
    assert!(matches!(
        show_desk.fast_path,
        Some(FastPathIntent::WindowControl {
            kind: WindowControlKind::ShowDesktop
        })
    ));
    let max_win = analyze_prompt("Maximize window");
    assert!(matches!(
        max_win.fast_path,
        Some(FastPathIntent::WindowControl {
            kind: WindowControlKind::MaximizeActive
        })
    ));
    let close_win = analyze_prompt("Close Notepad");
    assert!(matches!(
        close_win.fast_path,
        Some(FastPathIntent::CloseApp { ref app_query }) if app_query == "Notepad"
    ));
    assert!(close_win.has_close_intent);
    assert!(close_win.app_intent.is_none());
    assert!(close_win.bare_app_candidate.is_none());

    // Rust source filename must NOT trigger URL/browser intent.
    let rust_file = analyze_prompt("Read main.rs and explain it");
    assert!(rust_file.browser_intent.is_none());
    assert!(rust_file.task_classes.contains(&TaskClass::FileOps));
    assert!(!rust_file.observation_plan.need_cdp);
    assert!(!rust_file.observation_plan.need_vision);
}

#[test]
fn ground_prompt_boosts_type_region_synonyms_quotes_and_enforces_forbidden_tools() {
    let uia = vec![
        CompactElement {
            id: None,
            name: "Preferences".to_string(),
            automation_id: "prefsBtn".to_string(),
            control_type: 50000,
            control_type_name: "Button".to_string(),
            rect: Rect {
                left: 1180,
                top: 12,
                right: 1260,
                bottom: 44,
            },
            is_enabled: true,
            has_focus: false,
            ..Default::default()
        },
        CompactElement {
            id: None,
            name: "Preferences overview".to_string(),
            automation_id: "prefsHeader".to_string(),
            control_type: 50020,
            control_type_name: "Text".to_string(),
            rect: Rect {
                left: 300,
                top: 400,
                right: 600,
                bottom: 440,
            },
            is_enabled: true,
            has_focus: false,
            ..Default::default()
        },
    ];
    let sections = vec![UiSection {
        id: 1,
        kind: "top_bar".to_string(),
        rect: Rect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 60,
        },
        mark_ids: Vec::new(),
        label: "Top bar".to_string(),
    }];
    let windows = vec![sample_window(42, "Demo App", "demo.exe")];

    let analysis = analyze_prompt(r#"Click the "Settings" button in the top bar"#);
    assert_eq!(analysis.quoted_literals, vec!["Settings".to_string()]);
    assert!(analysis.spatial_hints.contains(&SpatialRegion::TopBar));

    let res = ground_prompt(&analysis, &windows, &uia, &[], None, &[], &sections);
    let top = res
        .pre_matched_targets
        .first()
        .expect("expected synonym + type + region match");
    assert_eq!(top.label, "Preferences");
    assert_eq!(top.automation_id.as_deref(), Some("prefsBtn"));
    assert_eq!(top.control_type.as_deref(), Some("Button"));
    assert_eq!(top.region.as_deref(), Some("top_bar"));
    assert_eq!(top.window_id, Some(42));
    assert!(res.suppress_vision_for_confident_uia);

    // Local app launch forbids hallucinated browser launch.
    let app_analysis = analyze_prompt("Open Calculator");
    let app_res = ground_prompt(&app_analysis, &[], &[], &[], None, &[], &[]);
    assert!(
        app_res
            .forbidden_tools
            .iter()
            .any(|t| t == "launch_browser")
    );

    // Annotation forbids draw_canvas; drawing forbids annotate_screen.
    let ann_analysis = analyze_prompt("Highlight the Save button");
    let ann_res = ground_prompt(&ann_analysis, &[], &uia, &[], None, &[], &[]);
    assert!(ann_res.forbidden_tools.iter().any(|t| t == "draw_canvas"));

    let draw_analysis = analyze_prompt("Sketch a house on the canvas");
    let draw_res = ground_prompt(&draw_analysis, &[], &[], &[], None, &[], &[]);
    assert!(
        draw_res
            .forbidden_tools
            .iter()
            .any(|t| t == "annotate_screen")
    );
}

#[test]
fn preprocess_handles_non_ascii_online_suffix_and_canvas_shapes() {
    let non_ascii = analyze_prompt("Ouvrir résumé café et puis cliquer");
    assert!(!non_ascii.clauses.is_empty());

    let online = analyze_prompt("Search the web for rust online");
    match online.fast_path {
        Some(FastPathIntent::WebSearch { ref query, .. }) => {
            assert_eq!(query, "rust");
        }
        other => panic!("expected WebSearch fast path for 'rust online', got {other:?}"),
    }

    let paint_circle = analyze_prompt("Draw a circle in Paint");
    assert!(paint_circle.requires_drawing);
    assert!(!paint_circle.requires_annotation);

    let text_box = analyze_prompt("Click the text box and type hello");
    assert!(!text_box.requires_annotation);
}

#[test]
fn analyze_handles_bare_app_names_close_off_and_negative_commands() {
    for raw in ["Notepad", "notepad", "Calculator", "chrome"] {
        let a = analyze_prompt(raw);
        assert_eq!(a.bare_app_candidate.as_deref(), Some(raw));
        assert!(
            a.app_intent.is_none(),
            "bare app must not pollute app_intent"
        );
        assert!(a.forbidden_tools.is_empty());
        assert!(a.observation_plan.windows_only);
    }

    for non_app in [
        "hello",
        "thanks",
        "stop",
        "what?",
        "notes.txt",
        "youtube.com",
    ] {
        let a = analyze_prompt(non_app);
        assert!(
            a.bare_app_candidate.is_none(),
            "{non_app} must not be bare app"
        );
    }

    for tab_cmd in [
        "close tab",
        "close a tab",
        "Close this tab",
        "close chrome tab",
    ] {
        let a = analyze_prompt(tab_cmd);
        assert!(
            matches!(a.fast_path, Some(FastPathIntent::CloseTab)),
            "{tab_cmd}: {a:?}"
        );
        assert!(a.has_close_intent);
        assert!(a.observation_plan.need_cdp);
    }

    let turn_off = analyze_prompt("turn off Spotify");
    assert!(matches!(
        turn_off.fast_path,
        Some(FastPathIntent::CloseApp { ref app_query }) if app_query == "Spotify"
    ));
    assert!(turn_off.has_close_intent);
    assert!(turn_off.app_intent.is_none());

    let neg = analyze_prompt("don't open notepad");
    assert!(neg.is_negated);
    assert!(neg.app_intent.is_none());
    assert!(neg.bare_app_candidate.is_none());
    assert!(neg.fast_path.is_none());

    let wifi_off = analyze_prompt("turn off wifi");
    assert!(wifi_off.fast_path.is_none());
    let pc_off = analyze_prompt("shut down pc");
    assert!(pc_off.fast_path.is_none());
    let yt_tab = analyze_prompt("close youtube tab");
    assert!(!matches!(
        yt_tab.fast_path,
        Some(FastPathIntent::CloseApp { .. })
    ));
}

#[test]
fn paint_app_name_open_and_close_never_trigger_requires_drawing() {
    for prompt in [
        "Close MS Paint",
        "Close ms paint.",
        "Now close Emir's Paint and don't save this.",
        "Now close ava's paint.",
        "Open MS Paint",
        "Open name is paint",
        "close paint",
    ] {
        let a = analyze_prompt(prompt);
        assert!(
            !a.requires_drawing,
            "prompt `{prompt}` must not set requires_drawing=true: {a:?}"
        );
    }

    let close_paint = analyze_prompt("Close MS Paint");
    assert!(matches!(
        close_paint.fast_path,
        Some(FastPathIntent::CloseApp { .. })
    ));

    let open_paint = analyze_prompt("Open MS Paint");
    assert!(open_paint.app_intent.is_some());

    for draw_prompt in [
        "Open MS Paint and draw a cat",
        "Draw a circle in Paint",
        "Paint a house",
        "Paint an apple on the canvas",
    ] {
        let a = analyze_prompt(draw_prompt);
        assert!(
            a.requires_drawing,
            "prompt `{draw_prompt}` should set requires_drawing=true: {a:?}"
        );
    }
}

#[test]
fn screen_overlay_draw_svg_and_plural_circles_route_to_annotate_not_paint() {
    use seadive_intelligence::ToolGateFlags;

    for prompt in [
        "draw a svg cat on the screen",
        "Draw a zig-zag on the screen",
        "draw circles around the flying dragons on my screen wallpaper",
        "draw an SVG flowchart on my screen pointing at the active window and spotlight it",
        "draw a diagram on my desktop",
    ] {
        let pre = preprocess_prompt(prompt, &[], &[], &[], None, &[]);
        assert!(
            pre.requires_annotation,
            "prompt `{prompt}` must set requires_annotation=true: {pre:?}"
        );
        assert!(
            !pre.requires_drawing,
            "prompt `{prompt}` must NOT hijack to MS Paint (requires_drawing=false): {pre:?}"
        );
        let flags = ToolGateFlags::from_preprocess(Some(&pre), false);
        assert!(
            flags.allows(ToolGateFlags::ANNOTATE),
            "prompt `{prompt}` must include annotate_screen in tool gate"
        );
        assert!(
            !flags.allows(ToolGateFlags::DRAW),
            "prompt `{prompt}` must NOT force draw_canvas in tool gate"
        );
    }
}
