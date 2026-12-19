use seadive_windows::{
    BrowserInstallation, StartAppEntry, detect_default_browser, extract_executable_from_command,
    is_uri_scheme_registered, jaro_winkler, list_installed_browsers, list_start_apps,
    match_start_app, resolve_browser_executable, suggest_start_apps,
};

#[test]
fn enumerates_live_start_menu_apps_and_checks_uri_schemes() {
    let apps = match list_start_apps() {
        Ok(list) => list,
        Err(e) => panic!("list_start_apps failed: {e}"),
    };
    assert!(
        !apps.is_empty(),
        "FOLDERID_AppsFolder must enumerate installed Windows applications"
    );
    assert!(
        apps.iter()
            .all(|a| !a.name.is_empty() && !a.aumid.is_empty())
    );

    assert!(is_uri_scheme_registered("http"));
    assert!(!is_uri_scheme_registered("seadive-nonexistent-scheme-xyz"));
}

#[test]
fn matches_installed_apps_by_name_aumid_prefix_and_normalizes_separators() {
    let sample = vec![
        StartAppEntry {
            name: "Copilot".to_string(),
            aumid: "Microsoft.MicrosoftOfficeHub_8wekyb3d8bbwe!Microsoft.MicrosoftOfficeHub"
                .to_string(),
        },
        StartAppEntry {
            name: "Paint".to_string(),
            aumid: "Microsoft.Paint_8wekyb3d8bbwe!App".to_string(),
        },
        StartAppEntry {
            name: "Antigravity IDE".to_string(),
            aumid: "Google.AntigravityIDE".to_string(),
        },
        StartAppEntry {
            name: "Microsoft Store".to_string(),
            aumid: "Microsoft.WindowsStore_8wekyb3d8bbwe!App".to_string(),
        },
    ];

    assert_eq!(
        match_start_app("copilot", &sample).map(|a| a.aumid.as_str()),
        Some("Microsoft.MicrosoftOfficeHub_8wekyb3d8bbwe!Microsoft.MicrosoftOfficeHub")
    );
    assert_eq!(
        match_start_app("Microsoft Copilot", &sample).map(|a| a.name.as_str()),
        Some("Copilot")
    );
    assert_eq!(
        match_start_app("ms-paint", &sample).map(|a| a.name.as_str()),
        Some("Paint")
    );
    assert_eq!(
        match_start_app("Antigravity", &sample).map(|a| a.name.as_str()),
        Some("Antigravity IDE")
    );
    assert_eq!(
        match_start_app("Google.AntigravityIDE", &sample).map(|a| a.name.as_str()),
        Some("Antigravity IDE")
    );
    assert_eq!(
        match_start_app(
            "shell:AppsFolder\\Microsoft.Copilot_8wekyb3d8bbwe!App",
            &sample
        )
        .map(|a| a.name.as_str()),
        Some("Copilot")
    );
    assert!(match_start_app("nonexistent_app_zzz", &sample).is_none());
    assert!(match_start_app("seadive_nonexistent_store_app_xyz", &sample).is_none());

    let steam_sample = vec![
        StartAppEntry {
            name: "Steam Support Center".to_string(),
            aumid: "http://support.steampowered.com/".to_string(),
        },
        StartAppEntry {
            name: "Steam".to_string(),
            aumid: r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Steam\Steam.exe".to_string(),
        },
    ];
    assert_eq!(
        match_start_app("steam", &steam_sample).map(|a| a.name.as_str()),
        Some("Steam")
    );

    let suggestions = suggest_start_apps("copil", &sample, 3);
    assert_eq!(suggestions, vec!["Copilot".to_string()]);
}

#[test]
fn matches_fuzzy_typos_acronyms_and_aliases() {
    let sample = vec![
        StartAppEntry {
            name: "Visual Studio Code".to_string(),
            aumid: "Microsoft.VisualStudioCode".to_string(),
        },
        StartAppEntry {
            name: "Calculator".to_string(),
            aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string(),
        },
        StartAppEntry {
            name: "Adobe Photoshop 2026".to_string(),
            aumid: "Adobe.Photoshop".to_string(),
        },
        StartAppEntry {
            name: "File Explorer".to_string(),
            aumid: "Microsoft.Windows.Explorer".to_string(),
        },
        StartAppEntry {
            name: "Terminal".to_string(),
            aumid: "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string(),
        },
    ];

    assert_eq!(
        match_start_app("vscode", &sample).map(|a| a.name.as_str()),
        Some("Visual Studio Code")
    );
    assert_eq!(
        match_start_app("vs code", &sample).map(|a| a.name.as_str()),
        Some("Visual Studio Code")
    );
    assert_eq!(
        match_start_app("calcuator", &sample).map(|a| a.name.as_str()),
        Some("Calculator")
    );
    assert_eq!(
        match_start_app("photshop", &sample).map(|a| a.name.as_str()),
        Some("Adobe Photoshop 2026")
    );
    assert_eq!(
        match_start_app("windows explorer", &sample).map(|a| a.name.as_str()),
        Some("File Explorer")
    );
    assert_eq!(
        match_start_app("wt", &sample).map(|a| a.name.as_str()),
        Some("Terminal")
    );
    assert!(match_start_app("completely unrelated xyz99", &sample).is_none());
}

#[test]
fn parses_registry_commands_and_discovers_browsers() {
    assert_eq!(
        extract_executable_from_command(
            r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --single-argument %1"#
        )
        .as_deref(),
        Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe")
    );
    assert_eq!(
        extract_executable_from_command(r#"C:\Tools\mybrowser.exe "%1""#).as_deref(),
        Some(r"C:\Tools\mybrowser.exe")
    );
    assert!(extract_executable_from_command("   ").is_none());

    let installed: Vec<BrowserInstallation> = list_installed_browsers();
    assert!(
        !installed.is_empty(),
        "Windows host should have at least one browser (e.g. Edge)"
    );
    for b in &installed {
        assert!(!b.name.is_empty());
        assert!(!b.executable.as_os_str().is_empty());
    }

    if let Some(primary) = detect_default_browser() {
        assert!(!primary.name.is_empty());
        assert!(primary.executable.is_file());
    }

    let resolved_default = resolve_browser_executable(None);
    assert!(resolved_default.is_some());
}

#[test]
fn jaro_winkler_handles_stack_and_unicode_heap_fallback_consistently() {
    assert!((jaro_winkler("", "") - 1.0).abs() < 1e-12);
    assert!((jaro_winkler("calc", "") - 0.0).abs() < 1e-12);
    assert!((jaro_winkler("martha", "marhta") - 0.961_111_111).abs() < 1e-5);
    let long_a = "Application ".repeat(8) + "日本語テスト";
    let long_b = "Application ".repeat(8) + "日本語テス";
    let sim = jaro_winkler(&long_a, &long_b);
    assert!(
        sim > 0.95 && sim <= 1.0,
        "expected high similarity, got {sim}"
    );
}
