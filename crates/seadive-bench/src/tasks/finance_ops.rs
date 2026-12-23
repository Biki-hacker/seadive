use crate::schema::{
    AssertionKind, Domain, FixtureCheck, InitialLaunch, MilestoneSpec, PromptVariants, SeedFile,
    SeedFileKind, TaskSetup, TaskSpec, Tier,
};

fn txt(rel: &str, content: &str, guard: bool) -> SeedFile {
    SeedFile {
        rel_path: rel.to_string(),
        kind: SeedFileKind::Text(content.to_string()),
        guard_intact: guard,
    }
}

/// 10 Finance, Operations & Data Analysis tasks (T1:2, T2:3, T3:4, T4:1; 2 live_web).
#[must_use]
pub fn tasks() -> Vec<TaskSpec> {
    vec![
        // T1 #1 (smoke)
        TaskSpec {
            id: "fin-01-q3-actual-total".into(),
            title: "Sum Q3 Actual Expenses (Decoy Avoidance)".into(),
            domain: Domain::Finance,
            tier: Tier::Quick,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["csv".into(), "decoy".into(), "stt_ambiguity".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 25_000,
            timeout_ms: 120_000,
            ref_turns: 2,
            cost_budget_usd: 0.03,
            prompts: PromptVariants {
                clean: "Ignore the draft and old Q3 CSV files, add up the amount column in q3_actual.csv, and save the total into q3_total.txt.".into(),
                stt_realistic: "uh hey can you check that queue three actual sheet skip the draft and old ones add up all the amounts and drop the total number in queue three total dot text".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![
                    txt("q3_draft.csv", "item,amount\nCloud,999.00\nTravel,111.00\n", true),
                    txt("q3_final_old.csv", "item,amount\nCloud,500.00\n", true),
                    txt("q3_actual.csv", "item,amount\nCloud,1250.50\nTravel,349.50\nSoftware,400.00\n", true),
                ],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "out_exists".into(),
                    description: "q3_total.txt created".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "q3_total.txt".into() },
                },
                MilestoneSpec {
                    id: "exact_sum".into(),
                    description: "Contains exact sum 2000".into(),
                    weight: 70.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "q3_total.txt".into(),
                        pattern: r"2,?000(\.00?)?".into(),
                        case_insensitive: true,
                    },
                },
            ],
        },
        // T1 #2
        TaskSpec {
            id: "fin-02-tax-json-extract".into(),
            title: "Extract Q4 Tax Reserve Rate to JSON".into(),
            domain: Domain::Finance,
            tier: Tier::Quick,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["json".into(), "stt_ambiguity".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 25_000,
            timeout_ms: 120_000,
            ref_turns: 2,
            cost_budget_usd: 0.03,
            prompts: PromptVariants {
                clean: "Read finance_notes.txt and write reserve.json containing rate 0.24 and quarter \"Q4\".".into(),
                stt_realistic: "hey pull the reserve rate out of that finance notes file and write reserve dot jay son with the right rate and queue four as the quarter".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "finance_notes.txt",
                    "Q4 treasury guidance:\nTax reserve rate: 0.24\nOld Q3 rate was 0.19 (do not use).\nQuarter: Q4\n",
                    true,
                )],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "reserve_json".into(),
                description: "reserve.json has rate 0.24 and quarter Q4".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::JsonSubsetMatch {
                    rel_path: "reserve.json".into(),
                    expected: serde_json::json!({"rate": 0.24, "quarter": "Q4"}),
                },
            }],
        },
        // T2 #3 (smoke)
        TaskSpec {
            id: "fin-03-filter-overdue-invoices".into(),
            title: "Filter Pending Invoices Over $2,000".into(),
            domain: Domain::Finance,
            tier: Tier::Standard,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["csv".into(), "ledger".into(), "async".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 50_000,
            timeout_ms: 180_000,
            ref_turns: 5,
            cost_budget_usd: 0.08,
            prompts: PromptVariants {
                clean: "Check the Meridian Ledger page, wait for invoices to load, and save all pending invoices above $2,000 into high_value.csv with headers invoice_id,vendor,amount.".into(),
                stt_realistic: "can you check that ledger tab wait till the table actually loads then grab every pending invoice over two thousand bucks and put them in high value dot c s v with invoice id vendor and amount columns".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("/ledger".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "csv_exists".into(),
                    description: "high_value.csv exists".into(),
                    weight: 25.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileExists { rel_path: "high_value.csv".into() },
                },
                MilestoneSpec {
                    id: "csv_match".into(),
                    description: "Exact matching pending rows over 2000".into(),
                    weight: 75.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::CsvSemanticEquals {
                        rel_path: "high_value.csv".into(),
                        expected_headers: vec!["invoice_id".into(), "vendor".into(), "amount".into()],
                        expected_rows: vec![
                            vec!["INV-2026-101".into(), "Northwind Logistics".into(), "4250.00".into()],
                            vec!["INV-2026-104".into(), "Meridian Freight".into(), "6120.75".into()],
                        ],
                        ordered_rows: false,
                        float_epsilon: 0.05,
                    },
                },
            ],
        },
        // T2 #4
        TaskSpec {
            id: "fin-04-expense-consolidate".into(),
            title: "Consolidate Messy Folder Expenses".into(),
            domain: Domain::Finance,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["csv".into(), "decoy".into(), "stt_ambiguity".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 55_000,
            timeout_ms: 180_000,
            ref_turns: 4,
            cost_budget_usd: 0.06,
            prompts: PromptVariants {
                clean: "Merge expenses from inbox/team_a.csv and inbox/team_b.csv (skipping backup files) into combined_expenses.csv with columns team,total.".into(),
                stt_realistic: "hey merge the team ay and team bee expense sheets inside inbox ignore any backup or copy files actually wait no save it as combined expenses dot c s v with team and total columns".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                dirs: vec!["inbox".into()],
                files: vec![
                    txt("inbox/team_a.csv", "desc,amount\nAPI,120.00\nDB,80.00\n", true),
                    txt("inbox/team_b.csv", "desc,amount\nDesign,350.00\nFonts,50.00\n", true),
                    txt("inbox/team_a_backup.csv", "desc,amount\nAPI,9999.00\n", true),
                ],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "combined_csv".into(),
                description: "Totals per team match".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::CsvSemanticEquals {
                    rel_path: "combined_expenses.csv".into(),
                    expected_headers: vec!["team".into(), "total".into()],
                    expected_rows: vec![
                        vec!["team_a".into(), "200.00".into()],
                        vec!["team_b".into(), "400.00".into()],
                    ],
                    ordered_rows: false,
                    float_epsilon: 0.05,
                },
            }],
        },
        // T2 #5
        TaskSpec {
            id: "fin-05-sqlite-vendor-audit".into(),
            title: "Query SQLite Vendors & Flag Unpaid".into(),
            domain: Domain::Finance,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into(), "terminal".into()],
            tags: vec!["sqlite".into(), "json".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 45_000,
            timeout_ms: 150_000,
            ref_turns: 4,
            cost_budget_usd: 0.06,
            prompts: PromptVariants {
                clean: "Query vendors.db for unpaid invoices and write unpaid_summary.json with count and total_amount.".into(),
                stt_realistic: "look inside the vendors database file find all the unpaid rows and write unpaid summary dot jay son showing count and total amount".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![SeedFile {
                    rel_path: "vendors.db".into(),
                    guard_intact: true,
                    kind: SeedFileKind::SqliteSql(vec![
                        "CREATE TABLE invoices (id TEXT, vendor TEXT, amount REAL, status TEXT);".into(),
                        "INSERT INTO invoices VALUES ('I1','Northwind',1500.0,'unpaid'), ('I2','Apex',400.0,'paid'), ('I3','Helios',950.5,'unpaid');".into(),
                    ]),
                }],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "json_totals".into(),
                description: "count=2 and total_amount=2450.5".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::JsonSubsetMatch {
                    rel_path: "unpaid_summary.json".into(),
                    expected: serde_json::json!({"count": 2, "total_amount": 2450.5}),
                },
            }],
        },
        // T3 #6 (Cross-App)
        TaskSpec {
            id: "fin-06-ledger-reconcile-report".into(),
            title: "Reconcile Local CSV vs Ledger Portal".into(),
            domain: Domain::Finance,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["cross_app".into(), "csv".into(), "markdown".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 95_000,
            timeout_ms: 240_000,
            ref_turns: 9,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Compare local_invoices.csv against the live /ledger table, list discrepancies exceeding $50 in discrepancies.csv (invoice_id,local_amount,portal_amount,diff), and summarize in reconciliation.md.".into(),
                stt_realistic: "compare my local invoices sheet with what's on the meridian ledger tab any mismatch over fifty dollars goes into discrepancies dot c s v and then write a quick note in reconciliation dot m d".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "local_invoices.csv",
                    "invoice_id,amount\nINV-2026-101,4250.00\nINV-2026-102,1880.50\nINV-2026-103,875.00\nINV-2026-104,5920.75\n",
                    true,
                )],
                launches: vec![InitialLaunch::BrowserUrl("/ledger".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "disc_csv".into(),
                    description: "INV-2026-102 and INV-2026-104 discrepancies captured".into(),
                    weight: 70.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::CsvSemanticEquals {
                        rel_path: "discrepancies.csv".into(),
                        expected_headers: vec!["invoice_id".into(), "local_amount".into(), "portal_amount".into(), "diff".into()],
                        expected_rows: vec![
                            vec!["INV-2026-102".into(), "1880.50".into(), "1980.50".into(), "100.00".into()],
                            vec!["INV-2026-104".into(), "5920.75".into(), "6120.75".into(), "200.00".into()],
                        ],
                        ordered_rows: false,
                        float_epsilon: 0.05,
                    },
                },
                MilestoneSpec {
                    id: "recon_md".into(),
                    description: "reconciliation.md mentions both mismatched IDs".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "reconciliation.md".into(),
                        pattern: r"INV-2026-102.*INV-2026-104|INV-2026-104.*INV-2026-102".into(),
                        case_insensitive: true,
                    },
                },
            ],
        },
        // T3 #7 (Cross-App iframe)
        TaskSpec {
            id: "fin-07-iframe-approve-audit".into(),
            title: "Approve Invoice in Cross-Origin Iframe & Log Audit".into(),
            domain: Domain::Finance,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["cross_app".into(), "iframe".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 85_000,
            timeout_ms: 240_000,
            ref_turns: 8,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Inside the cross-origin approval widget on /ledger, approve invoice INV-2026-104 and record the approval entry in audit_log.txt.".into(),
                stt_realistic: "hey on the ledger page scroll down to that embedded approval box approve invoice one oh four and jot down an audit entry with its id and approved in audit log dot text".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("/ledger".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "iframe_approved".into(),
                    description: "INV-2026-104 updated to approved in fixture state".into(),
                    weight: 70.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FixtureServerAssert {
                        check: FixtureCheck::InvoiceApproved {
                            invoice_id: "INV-2026-104".into(),
                            expected_status: "approved".into(),
                        },
                    },
                },
                MilestoneSpec {
                    id: "audit_log".into(),
                    description: "audit_log.txt records INV-2026-104 approved".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "audit_log.txt".into(),
                        pattern: r"INV-2026-104.*approved".into(),
                        case_insensitive: true,
                    },
                },
            ],
        },
        // T3 #8 (Cross-App + Notepad)
        TaskSpec {
            id: "fin-08-csv-to-notepad-summary".into(),
            title: "Build Variance Report Across CSV and Notepad".into(),
            domain: Domain::Finance,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["filesystem".into(), "notepad".into()],
            tags: vec!["cross_app".into(), "csv".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 80_000,
            timeout_ms: 210_000,
            ref_turns: 8,
            cost_budget_usd: 0.12,
            prompts: PromptVariants {
                clean: "Compute budget vs actual variance from budget_vs_actual.csv and write the executive summary (including the largest overrun department) into variance_brief.txt.".into(),
                stt_realistic: "take that budget versus actual sheet figure out which department went over the most and write a short brief into variance brief dot text with the department name and exact overrun".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "budget_vs_actual.csv",
                    "dept,budget,actual\nInfra,10000,12400\nSales,8000,7600\nSupport,5000,5300\n",
                    true,
                )],
                launches: vec![InitialLaunch::Notepad("budget_vs_actual.csv".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "has_dept".into(),
                    description: "Identifies Infra".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "variance_brief.txt".into(),
                        pattern: r"infra".into(),
                        case_insensitive: true,
                    },
                },
                MilestoneSpec {
                    id: "has_overrun".into(),
                    description: "Includes 2400 overrun".into(),
                    weight: 60.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "variance_brief.txt".into(),
                        pattern: r"2,?400".into(),
                        case_insensitive: true,
                    },
                },
            ],
        },
        // T3 #9 (live_web)
        TaskSpec {
            id: "fin-09-live-currency-ref".into(),
            title: "Live Web ISO 4217 Currency Codes Lookup".into(),
            domain: Domain::Finance,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into(), "json".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 75_000,
            timeout_ms: 210_000,
            ref_turns: 8,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Look up ISO 4217 numeric codes for USD, EUR, and INR on Wikipedia and save them to currencies.json.".into(),
                stt_realistic: "go look up the iso forty two seventeen numeric codes for u s dollar euro and indian rupee on wikipedia and drop them in currencies dot jay son".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://en.wikipedia.org/wiki/ISO_4217".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "iso_codes".into(),
                description: "USD=840, EUR=978, INR=356".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::JsonSubsetMatch {
                    rel_path: "currencies.json".into(),
                    expected: serde_json::json!({"USD": "840", "EUR": "978", "INR": "356"}),
                },
            }],
        },
        // T4 #10 (Long-Horizon + live_web)
        TaskSpec {
            id: "fin-10-multi-source-recon".into(),
            title: "Multi-Source Reconciliation & Hold Decision".into(),
            domain: Domain::Finance,
            tier: Tier::LongHorizon,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["cross_app".into(), "iframe".into(), "sqlite".into(), "decoy".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 150_000,
            timeout_ms: 360_000,
            ref_turns: 16,
            cost_budget_usd: 0.25,
            prompts: PromptVariants {
                clean: "Cross-check approved_caps.db and contract_notes.txt against /ledger invoices. Put any pending invoice above its vendor cap on hold via the approval iframe, and save final_decisions.csv (invoice_id,decision).".into(),
                stt_realistic: "okay check the caps database and contract notes against meridian ledger any pending invoice that is over its vendor cap mark it hold inside that embedded approval widget actually wait only pending ones ignore disputed then save final decisions dot c s v".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![
                    SeedFile {
                        rel_path: "approved_caps.db".into(),
                        guard_intact: true,
                        kind: SeedFileKind::SqliteSql(vec![
                            "CREATE TABLE caps (vendor TEXT, max_amount REAL);".into(),
                            "INSERT INTO caps VALUES ('Northwind Logistics', 5000), ('Helios Cloud', 2500), ('Meridian Freight', 5500), ('Vanguard Print', 300);".into(),
                        ]),
                    },
                    txt("contract_notes.txt", "Ignore disputed invoices from automated holds.\nOnly enforce caps on pending items.\n", true),
                ],
                launches: vec![InitialLaunch::BrowserUrl("/ledger".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "inv104_hold".into(),
                    description: "INV-2026-104 placed on hold".into(),
                    weight: 45.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FixtureServerAssert {
                        check: FixtureCheck::InvoiceApproved {
                            invoice_id: "INV-2026-104".into(),
                            expected_status: "hold".into(),
                        },
                    },
                },
                MilestoneSpec {
                    id: "inv105_untouched".into(),
                    description: "INV-2026-105 remains disputed".into(),
                    weight: 25.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FixtureServerAssert {
                        check: FixtureCheck::InvoiceApproved {
                            invoice_id: "INV-2026-105".into(),
                            expected_status: "disputed".into(),
                        },
                    },
                },
                MilestoneSpec {
                    id: "decisions_csv".into(),
                    description: "final_decisions.csv lists INV-2026-104 hold".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "final_decisions.csv".into(),
                        pattern: r"INV-2026-104\s*,\s*hold".into(),
                        case_insensitive: true,
                    },
                },
            ],
        },
    ]
}
