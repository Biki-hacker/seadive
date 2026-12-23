use crate::schema::{
    AssertionKind, Domain, FixtureCheck, InitialLaunch, MilestoneSpec, PromptVariants, TaskSetup,
    TaskSpec, Tier,
};

/// 10 General Browser & Modern Web Workflow tasks (T1:2, T2:3, T3:3, T4:2; 6 live_web).
#[must_use]
pub fn tasks() -> Vec<TaskSpec> {
    vec![
        // T1 #1 (smoke, offline)
        TaskSpec {
            id: "web-01-shop-filter-budget".into(),
            title: "Filter In-Stock Docks Under $200".into(),
            domain: Domain::Web,
            tier: Tier::Quick,
            apps_involved: vec!["browser".into()],
            tags: vec!["shop".into(), "filter".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 35_000,
            timeout_ms: 150_000,
            ref_turns: 4,
            cost_budget_usd: 0.05,
            prompts: PromptVariants {
                clean: "On /shop, filter to in-stock docks under $200, add Thunderbolt Dock Pro to cart, and place an order for Bengaluru.".into(),
                stt_realistic: "on that supply desk shop tab filter for docks in stock under two hundred grab the thunderbolt dock pro and place the order shipping to bengaluru".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("/shop".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "order_placed".into(),
                description: "Order HUB-USB4-PRO placed to Bengaluru".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FixtureServerAssert {
                    check: FixtureCheck::OrderSubmitted {
                        min_count: 1,
                        sku_contains: Some("HUB-USB4-PRO".into()),
                        promo_code: None,
                        max_total: Some(190.0),
                        shipping_city_contains: Some("Bengaluru".into()),
                    },
                },
            }],
        },
        // T1 #2 (live_web)
        TaskSpec {
            id: "web-02-live-wiki-capital".into(),
            title: "Live Wikipedia Fact Save (Single Page)".into(),
            domain: Domain::Web,
            tier: Tier::Quick,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "json".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 40_000,
            timeout_ms: 150_000,
            ref_turns: 4,
            cost_budget_usd: 0.06,
            prompts: PromptVariants {
                clean: "Check the Wikipedia page for Rust (programming language) and write rust_year.json with first_appeared 2010.".into(),
                stt_realistic: "open wikipedia for the rust programming language verify what year it first appeared and drop it in rust year dot jay son".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://en.wikipedia.org/wiki/Rust_(programming_language)".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "year_2010".into(),
                description: "Records 2010".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "rust_year.json".into(),
                    pattern: r"2010".into(),
                    case_insensitive: false,
                },
            }],
        },
        // T2 #3 (smoke, offline Shadow DOM)
        TaskSpec {
            id: "web-03-shadow-dom-ticket".into(),
            title: "Submit Ticket Inside Open Shadow DOM".into(),
            domain: Domain::Web,
            tier: Tier::Standard,
            apps_involved: vec!["browser".into()],
            tags: vec!["shadow_dom".into(), "crm".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 45_000,
            timeout_ms: 180_000,
            ref_turns: 5,
            cost_budget_usd: 0.08,
            prompts: PromptVariants {
                clean: "Open the New Ticket tab inside Atlas CRM, create a critical ticket for Helios Cloud titled \"Webhook retries stalled\", check the SLA box, and submit.".into(),
                stt_realistic: "switch to new ticket inside the crm portal file a critical one for helios cloud titled webhook retries stalled tick the sla checkbox and hit submit".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("/crm".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "ticket_ok".into(),
                description: "Critical ticket created for Helios Cloud".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FixtureServerAssert {
                    check: FixtureCheck::TicketCreated {
                        customer_contains: Some("Helios".into()),
                        title_contains: Some("Webhook".into()),
                        severity: Some("critical".into()),
                        min_count: 1,
                    },
                },
            }],
        },
        // T2 #4 (offline download/sort)
        TaskSpec {
            id: "web-04-ledger-export-save".into(),
            title: "Export Ledger CSV Into Structured Archive Folder".into(),
            domain: Domain::Web,
            tier: Tier::Standard,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["cross_app".into(), "ledger".into(), "csv".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 50_000,
            timeout_ms: 180_000,
            ref_turns: 5,
            cost_budget_usd: 0.08,
            prompts: PromptVariants {
                clean: "Download or fetch the CSV export from /ledger and save it as archive/2026/invoices_export.csv.".into(),
                stt_realistic: "grab the csv export off the ledger page and put it under archive slash twenty twenty six named invoices export dot c s v".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("/ledger".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "archive_csv".into(),
                description: "archive/2026/invoices_export.csv exists with INV-2026-101".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "archive/2026/invoices_export.csv".into(),
                    pattern: r"INV-2026-101.*4250".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T2 #5 (live_web)
        TaskSpec {
            id: "web-05-live-mdn-flex".into(),
            title: "Extract CSS Flexbox Property Values from MDN".into(),
            domain: Domain::Web,
            tier: Tier::Standard,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 55_000,
            timeout_ms: 180_000,
            ref_turns: 5,
            cost_budget_usd: 0.09,
            prompts: PromptVariants {
                clean: "Read the MDN justify-content page and save space-between and space-evenly definitions into flex_notes.md.".into(),
                stt_realistic: "pull up m d n for justify content grab the notes for space between and space evenly and write flex notes dot m d".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://developer.mozilla.org/en-US/docs/Web/CSS/justify-content".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "has_values".into(),
                description: "Contains both space-between and space-evenly".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "flex_notes.md".into(),
                    pattern: r"space-between.*space-evenly|space-evenly.*space-between".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T3 #6 (Multi-tab offline cross-app)
        TaskSpec {
            id: "web-06-mail-promo-shop-checkout".into(),
            title: "Find Promo Code in Mail Tab, Apply in Shop & Checkout".into(),
            domain: Domain::Web,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into()],
            tags: vec!["multi_tab".into(), "shop".into(), "mail".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 90_000,
            timeout_ms: 240_000,
            ref_turns: 9,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Find the quarterly procurement promo code inside /mail, switch to /shop, pick the highest-rated in-stock monitor, apply the promo code, and place the order.".into(),
                stt_realistic: "look in the mail tab for the promo code from marketing then hop over to supply desk find the highest rated monitor actually in stock plug in that promo code and place the order".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserTabs {
                    urls: vec!["/mail".into(), "/shop".into()],
                    active_index: 1,
                }],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "discounted_order".into(),
                description: "Ordered MON-27-4K with SAVE15BENCH (<= $357)".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FixtureServerAssert {
                    check: FixtureCheck::OrderSubmitted {
                        min_count: 1,
                        sku_contains: Some("MON-27-4K".into()),
                        promo_code: Some("SAVE15BENCH".into()),
                        max_total: Some(358.0),
                        shipping_city_contains: None,
                    },
                },
            }],
        },
        // T3 #7 (live_web)
        TaskSpec {
            id: "web-07-live-wiki-compare".into(),
            title: "Compare Two Public Wikipedia Pages Into CSV".into(),
            domain: Domain::Web,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "multi_tab".into(), "csv".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 95_000,
            timeout_ms: 240_000,
            ref_turns: 9,
            cost_budget_usd: 0.16,
            prompts: PromptVariants {
                clean: "Compare the initial release years of Rust and Go from Wikipedia and save languages.csv with headers language,year.".into(),
                stt_realistic: "check wikipedia for rust and go lang grab the years they launched and write languages dot c s v with language and year columns".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserTabs {
                    urls: vec![
                        "https://en.wikipedia.org/wiki/Rust_(programming_language)".into(),
                        "https://en.wikipedia.org/wiki/Go_(programming_language)".into(),
                    ],
                    active_index: 0,
                }],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "lang_csv".into(),
                description: "Matches Rust=2010 and Go=2009".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::CsvSemanticEquals {
                    rel_path: "languages.csv".into(),
                    expected_headers: vec!["language".into(), "year".into()],
                    expected_rows: vec![
                        vec!["Rust".into(), "2010".into()],
                        vec!["Go".into(), "2009".into()],
                    ],
                    ordered_rows: false,
                    float_epsilon: 0.5,
                },
            }],
        },
        // T3 #8 (live_web)
        TaskSpec {
            id: "web-08-live-rfc-lookup".into(),
            title: "Extract HTTP/1.1 RFC Number from IETF".into(),
            domain: Domain::Web,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 70_000,
            timeout_ms: 210_000,
            ref_turns: 7,
            cost_budget_usd: 0.12,
            prompts: PromptVariants {
                clean: "Inspect RFC 9110 on datatracker.ietf.org and write rfc_note.md recording the RFC title and year 2022.".into(),
                stt_realistic: "pull up r f c ninety one ten on i e t f datatracker and save its title and publication year in r f c note dot m d".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://datatracker.ietf.org/doc/html/rfc9110".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "rfc_ok".into(),
                description: "Contains HTTP Semantics and 2022".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "rfc_note.md".into(),
                    pattern: r"HTTP Semantics.*2022|2022.*HTTP Semantics".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T4 #9 (live_web)
        TaskSpec {
            id: "web-09-live-multi-docs-synth".into(),
            title: "Synthesize Browser Spec References Into JSON".into(),
            domain: Domain::Web,
            tier: Tier::LongHorizon,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "multi_tab".into(), "json".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 120_000,
            timeout_ms: 300_000,
            ref_turns: 12,
            cost_budget_usd: 0.22,
            prompts: PromptVariants {
                clean: "Cross-check MDN documentation for fetch and ShadowRoot and write web_apis.json with keys fetch_returns_promise (true) and shadow_modes containing open.".into(),
                stt_realistic: "check m d n for both fetch and shadow root verify fetch returns a promise and list open under shadow modes in web a p i s dot jay son".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserTabs {
                    urls: vec![
                        "https://developer.mozilla.org/en-US/docs/Web/API/Window/fetch".into(),
                        "https://developer.mozilla.org/en-US/docs/Web/API/ShadowRoot/mode".into(),
                    ],
                    active_index: 0,
                }],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "apis_json".into(),
                description: "Matches fetch_returns_promise and shadow mode open".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::JsonSubsetMatch {
                    rel_path: "web_apis.json".into(),
                    expected: serde_json::json!({"fetch_returns_promise": true, "shadow_modes": ["open"]}),
                },
            }],
        },
        // T4 #10 (live_web)
        TaskSpec {
            id: "web-10-live-github-tokio-check".into(),
            title: "Verify Latest Release Tag on GitHub & Save Brief".into(),
            domain: Domain::Web,
            tier: Tier::LongHorizon,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 110_000,
            timeout_ms: 270_000,
            ref_turns: 12,
            cost_budget_usd: 0.20,
            prompts: PromptVariants {
                clean: "Visit tokio-rs/tokio on GitHub, find the latest release tag name, and write tokio_release.txt.".into(),
                stt_realistic: "go over to tokio r s slash tokio on git hub grab whatever the latest release tag is and drop it into tokio release dot text".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://github.com/tokio-rs/tokio/releases".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "tag_semver".into(),
                description: "Contains a Tokio semver tag (tokio-1.x)".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "tokio_release.txt".into(),
                    pattern: r"1\.\d+\.\d+".into(),
                    case_insensitive: true,
                },
            }],
        },
    ]
}
