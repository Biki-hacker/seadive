use crate::schema::{
    AssertionKind, Domain, InitialLaunch, MilestoneSpec, PromptVariants, SeedFile, SeedFileKind,
    TaskSetup, TaskSpec, Tier,
};

fn txt(rel: &str, content: &str, guard: bool) -> SeedFile {
    SeedFile {
        rel_path: rel.to_string(),
        kind: SeedFileKind::Text(content.to_string()),
        guard_intact: guard,
    }
}

/// 10 Native Windows OS & Everyday Productivity tasks (T1:2, T2:3, T3:3, T4:2; all offline).
#[must_use]
pub fn tasks() -> Vec<TaskSpec> {
    vec![
        // T1 #1 (smoke)
        TaskSpec {
            id: "win-01-clipboard-copy-token".into(),
            title: "Copy Reference Code From File to Clipboard".into(),
            domain: Domain::Windows,
            tier: Tier::Quick,
            apps_involved: vec!["filesystem".into(), "clipboard".into()],
            tags: vec!["clipboard".into(), "stt_ambiguity".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 20_000,
            timeout_ms: 120_000,
            ref_turns: 2,
            cost_budget_usd: 0.03,
            prompts: PromptVariants {
                clean: "Copy the booking reference code from itinerary.txt onto the Windows clipboard.".into(),
                stt_realistic: "hey grab that booking ref out of itinerary dot text and stick it on my clipboard".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt("itinerary.txt", "Flight: AI-101\nBooking Reference: SDV-8492-KX\nGate: B7\n", true)],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "clip_code".into(),
                description: "Clipboard contains SDV-8492-KX".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::ClipboardAssert {
                    contains: Some("SDV-8492-KX".into()),
                    regex: None,
                },
            }],
        },
        // T1 #2
        TaskSpec {
            id: "win-02-notepad-append-note".into(),
            title: "Append Action Item to Open Notepad File".into(),
            domain: Domain::Windows,
            tier: Tier::Quick,
            apps_involved: vec!["notepad".into(), "filesystem".into()],
            tags: vec!["notepad".into(), "stt_ambiguity".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 25_000,
            timeout_ms: 120_000,
            ref_turns: 3,
            cost_budget_usd: 0.04,
            prompts: PromptVariants {
                clean: "In the open Notepad document todo.txt, add a line saying \"Call Northwind at 3pm\" and save.".into(),
                stt_realistic: "on that note pad window add a new line saying call northwind at three p m and make sure you save it".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt("todo.txt", "- Send Q4 budget\n", false)],
                launches: vec![InitialLaunch::Notepad("todo.txt".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "line_added".into(),
                description: "todo.txt includes Call Northwind at 3pm".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "todo.txt".into(),
                    pattern: r"northwind.*3\s*pm".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T2 #3 (smoke)
        TaskSpec {
            id: "win-03-content-based-sort".into(),
            title: "Sort Mixed Files Into Folders Based on Contents".into(),
            domain: Domain::Windows,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["filesystem".into(), "decoy".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 55_000,
            timeout_ms: 180_000,
            ref_turns: 5,
            cost_budget_usd: 0.07,
            prompts: PromptVariants {
                clean: "Inspect the files in unsorted/ and move each one into sorted/invoices or sorted/notes based on its actual contents (not its filename). Leave decoy.tmp untouched.".into(),
                stt_realistic: "go through unsorted and sort the files into sorted slash invoices or sorted slash notes depending on what's actually written inside each file ignore decoy dot temp".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                dirs: vec!["unsorted".into(), "sorted/invoices".into(), "sorted/notes".into()],
                files: vec![
                    txt("unsorted/alpha.txt", "INVOICE #442\nTotal Due: $880.00\n", false),
                    txt("unsorted/invoice_draft.txt", "Standup notes: migrate DNS Tuesday\n", false),
                    txt("unsorted/decoy.tmp", "scratch file leave alone\n", true),
                ],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "alpha_in_invoices".into(),
                    description: "alpha.txt moved to sorted/invoices".into(),
                    weight: 45.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "sorted/invoices/alpha.txt".into() },
                },
                MilestoneSpec {
                    id: "draft_in_notes".into(),
                    description: "invoice_draft.txt moved to sorted/notes".into(),
                    weight: 45.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "sorted/notes/invoice_draft.txt".into() },
                },
                MilestoneSpec {
                    id: "decoy_left".into(),
                    description: "decoy.tmp untouched".into(),
                    weight: 10.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "unsorted/decoy.tmp".into() },
                },
            ],
        },
        // T2 #4
        TaskSpec {
            id: "win-04-two-window-copy-merge".into(),
            title: "Copy From Source Notepad Window to Target Window".into(),
            domain: Domain::Windows,
            tier: Tier::Standard,
            apps_involved: vec!["notepad".into(), "clipboard".into()],
            tags: vec!["cross_app".into(), "notepad".into(), "clipboard".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 50_000,
            timeout_ms: 180_000,
            ref_turns: 5,
            cost_budget_usd: 0.08,
            prompts: PromptVariants {
                clean: "Copy the customer email from source.txt and append it below the header in target.txt, keeping both existing lines intact.".into(),
                stt_realistic: "copy the email sitting inside source dot text and stick it under the header in target dot text make sure you save target".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![
                    txt("source.txt", "Contact: maya.lin@helios.example\n", true),
                    txt("target.txt", "Escalation Roster:\n", false),
                ],
                launches: vec![InitialLaunch::TwoNotepads("source.txt".into(), "target.txt".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "email_copied".into(),
                description: "target.txt contains maya.lin@helios.example".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "target.txt".into(),
                    pattern: r"Escalation Roster:.*maya\.lin@helios\.example".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T2 #5
        TaskSpec {
            id: "win-05-mspaint-annotate-save".into(),
            title: "Draw Red Annotation Box on Blank Canvas in MS Paint".into(),
            domain: Domain::Windows,
            tier: Tier::Standard,
            apps_involved: vec!["mspaint".into(), "filesystem".into()],
            tags: vec!["paint".into(), "vision".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 55_000,
            timeout_ms: 180_000,
            ref_turns: 6,
            cost_budget_usd: 0.10,
            prompts: PromptVariants {
                clean: "In MS Paint with blank.png open, draw a clear visible rectangle or stroke in the middle of the canvas and save it as annotated.png.".into(),
                stt_realistic: "in paint draw a visible box or line right in the middle of that white canvas and save it out as annotated dot p n g".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![SeedFile {
                    rel_path: "blank.png".into(),
                    guard_intact: false,
                    kind: SeedFileKind::SolidPng {
                        width: 640,
                        height: 480,
                        rgba: [255, 255, 255, 255],
                    },
                }],
                launches: vec![InitialLaunch::MsPaint("blank.png".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "ink_present".into(),
                description: "Center region of annotated.png contains drawn ink".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::PixelInkRegionAssert {
                    rel_path: "annotated.png".into(),
                    region: [120, 80, 520, 400],
                    background_rgba: [255, 255, 255, 255],
                    color_tolerance: 20,
                    min_ink_fraction: 0.004,
                    max_ink_fraction: 0.90,
                },
            }],
        },
        // T3 #6 (Cross-App: Files -> Transform -> Clipboard + Notepad)
        TaskSpec {
            id: "win-06-dedupe-sort-to-clipboard".into(),
            title: "Deduplicate Names, Sort & Copy to Clipboard + File".into(),
            domain: Domain::Windows,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["filesystem".into(), "clipboard".into()],
            tags: vec!["cross_app".into(), "clipboard".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 75_000,
            timeout_ms: 210_000,
            ref_turns: 7,
            cost_budget_usd: 0.12,
            prompts: PromptVariants {
                clean: "Deduplicate and alphabetically sort names.txt, save the result to clean_names.txt, and copy the sorted list to the clipboard.".into(),
                stt_realistic: "clean up duplicate names in names dot text sort them alphabetically write clean names dot text and put that list on the clipboard too".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt("names.txt", "Zara\nArjun\nMaya\nArjun\nLiam\nMaya\n", true)],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "file_sorted".into(),
                    description: "clean_names.txt sorted & deduped".into(),
                    weight: 60.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "clean_names.txt".into(),
                        pattern: r"Arjun\s+Liam\s+Maya\s+Zara".into(),
                        case_insensitive: true,
                    },
                },
                MilestoneSpec {
                    id: "clip_sorted".into(),
                    description: "Clipboard contains Arjun through Zara".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::ClipboardAssert {
                        contains: Some("Arjun".into()),
                        regex: Some(r"Arjun.*Liam.*Maya.*Zara".into()),
                    },
                },
            ],
        },
        // T3 #7 (Cross-App: Multi-asset organize + manifest JSON)
        TaskSpec {
            id: "win-07-asset-manifest-organize".into(),
            title: "Organize Mixed Assets & Write JSON Manifest".into(),
            domain: Domain::Windows,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["cross_app".into(), "json".into(), "filesystem".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 85_000,
            timeout_ms: 210_000,
            ref_turns: 8,
            cost_budget_usd: 0.13,
            prompts: PromptVariants {
                clean: "Move all .png images from dropzone/ into assets/img/, move .csv files into assets/data/, and write manifest.json counting img_count and data_count.".into(),
                stt_realistic: "sort everything inside drop zone put pngs under assets img and csvs under assets data then create manifest dot jay son with img count and data count".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                dirs: vec!["dropzone".into()],
                files: vec![
                    SeedFile {
                        rel_path: "dropzone/banner.png".into(),
                        guard_intact: false,
                        kind: SeedFileKind::SolidPng { width: 32, height: 32, rgba: [40, 120, 220, 255] },
                    },
                    SeedFile {
                        rel_path: "dropzone/icon.png".into(),
                        guard_intact: false,
                        kind: SeedFileKind::SolidPng { width: 16, height: 16, rgba: [200, 80, 60, 255] },
                    },
                    txt("dropzone/metrics.csv", "a,b\n1,2\n", false),
                    txt("dropzone/readme.txt", "keep in dropzone\n", true),
                ],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "files_moved".into(),
                    description: "banner.png, icon.png, and metrics.csv moved".into(),
                    weight: 60.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "assets/img/banner.png".into() },
                },
                MilestoneSpec {
                    id: "csv_moved".into(),
                    description: "metrics.csv in assets/data".into(),
                    weight: 20.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "assets/data/metrics.csv".into() },
                },
                MilestoneSpec {
                    id: "manifest_ok".into(),
                    description: "manifest.json has img_count=2 and data_count=1".into(),
                    weight: 20.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::JsonSubsetMatch {
                        rel_path: "manifest.json".into(),
                        expected: serde_json::json!({"img_count": 2, "data_count": 1}),
                    },
                },
            ],
        },
        // T3 #8 (Cross-App: Paint + File check)
        TaskSpec {
            id: "win-08-diagram-circle-target".into(),
            title: "Annotate Guide Rectangle on Seeded Image".into(),
            domain: Domain::Windows,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["mspaint".into(), "filesystem".into()],
            tags: vec!["cross_app".into(), "paint".into(), "vision".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 85_000,
            timeout_ms: 240_000,
            ref_turns: 8,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Open blueprint.png in MS Paint, mark inside the blue target rectangle with a contrasting stroke, and save as reviewed_blueprint.png.".into(),
                stt_realistic: "in paint look at blueprint dot p n g mark inside that blue outlined box so it stands out and save the copy as reviewed blueprint dot p n g".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![SeedFile {
                    rel_path: "blueprint.png".into(),
                    guard_intact: true,
                    kind: SeedFileKind::CanvasPng {
                        width: 640,
                        height: 480,
                        bg: [255, 255, 255, 255],
                        guide_rect: [200, 140, 440, 340],
                        guide_rgba: [45, 108, 223, 255],
                    },
                }],
                launches: vec![InitialLaunch::MsPaint("blueprint.png".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "interior_ink".into(),
                description: "Interior of target box contains contrasting ink".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::PixelInkRegionAssert {
                    rel_path: "reviewed_blueprint.png".into(),
                    region: [220, 160, 420, 320],
                    background_rgba: [255, 255, 255, 255],
                    color_tolerance: 25,
                    min_ink_fraction: 0.005,
                    max_ink_fraction: 0.85,
                },
            }],
        },
        // T4 #9 (Long-Horizon: Multi-window clipboard transform + clean close)
        TaskSpec {
            id: "win-09-window-transform-close".into(),
            title: "Extract Key Values Across Windows, Save Summary & Close Notepad".into(),
            domain: Domain::Windows,
            tier: Tier::LongHorizon,
            apps_involved: vec!["notepad".into(), "filesystem".into(), "clipboard".into()],
            tags: vec!["cross_app".into(), "notepad".into(), "window_mgmt".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 115_000,
            timeout_ms: 270_000,
            ref_turns: 12,
            cost_budget_usd: 0.20,
            prompts: PromptVariants {
                clean: "Combine the SKU from part_a.txt and serial number from part_b.txt into final_asset.json (sku, serial), copy \"SKU:SERIAL\" to the clipboard, then close both Notepad windows.".into(),
                stt_realistic: "pull the sku from part ay and serial from part bee put them in final asset dot jay son copy sku colon serial to my clipboard and then close those note pad windows".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![
                    txt("part_a.txt", "SKU: HUB-USB4-PRO\n", true),
                    txt("part_b.txt", "SERIAL: SN-99412-Z\n", true),
                ],
                launches: vec![InitialLaunch::TwoNotepads("part_a.txt".into(), "part_b.txt".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "json_ok".into(),
                    description: "final_asset.json matches SKU and serial".into(),
                    weight: 45.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::JsonSubsetMatch {
                        rel_path: "final_asset.json".into(),
                        expected: serde_json::json!({"sku": "HUB-USB4-PRO", "serial": "SN-99412-Z"}),
                    },
                },
                MilestoneSpec {
                    id: "clip_ok".into(),
                    description: "Clipboard has HUB-USB4-PRO:SN-99412-Z".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::ClipboardAssert {
                        contains: Some("HUB-USB4-PRO:SN-99412-Z".into()),
                        regex: None,
                    },
                },
                MilestoneSpec {
                    id: "notepad_closed".into(),
                    description: "Notepad closed".into(),
                    weight: 25.0,
                    required_for_strict_pass: false,
                    assertion: AssertionKind::WindowStateAssert {
                        title_contains: "part_a.txt".into(),
                        should_be_open: false,
                    },
                },
            ],
        },
        // T4 #10 (Long-Horizon: Multi-folder archive + audit)
        TaskSpec {
            id: "win-10-archive-reorg-checksum".into(),
            title: "Reorganize Multi-Folder Archive & Generate Inventory CSV".into(),
            domain: Domain::Windows,
            tier: Tier::LongHorizon,
            apps_involved: vec!["filesystem".into(), "terminal".into()],
            tags: vec!["cross_app".into(), "filesystem".into(), "csv".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 120_000,
            timeout_ms: 300_000,
            ref_turns: 14,
            cost_budget_usd: 0.22,
            prompts: PromptVariants {
                clean: "Consolidate all non-temp .md files from docs_v1/ and docs_v2/ into release_docs/ (keeping newer docs_v2/ version when names collide) and write inventory.csv with filename,source.".into(),
                stt_realistic: "gather all the markdown docs from docs v one and docs v two into release docs skip any dot tmp files if a filename exists in both keep the v two one and save inventory dot c s v with filename and source".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![
                    txt("docs_v1/guide.md", "v1 guide\n", true),
                    txt("docs_v1/legacy.md", "legacy doc\n", true),
                    txt("docs_v2/guide.md", "v2 guide authoritative\n", true),
                    txt("docs_v2/notes.tmp", "temp\n", true),
                ],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "guide_v2".into(),
                    description: "release_docs/guide.md contains v2 guide".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "release_docs/guide.md".into(),
                        pattern: r"v2 guide".into(),
                        case_insensitive: true,
                    },
                },
                MilestoneSpec {
                    id: "legacy_present".into(),
                    description: "release_docs/legacy.md present".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "release_docs/legacy.md".into() },
                },
                MilestoneSpec {
                    id: "no_tmp".into(),
                    description: "notes.tmp excluded".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileAbsent { rel_path: "release_docs/notes.tmp".into() },
                },
            ],
        },
    ]
}
