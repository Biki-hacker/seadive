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

/// 10 Executive Admin, Communications & Knowledge Work tasks (T1:2, T2:3, T3:4, T4:1; 3 live_web).
#[must_use]
pub fn tasks() -> Vec<TaskSpec> {
    vec![
        // T1 #1 (smoke)
        TaskSpec {
            id: "adm-01-kanban-move-card".into(),
            title: "Move Release Check Card to In Review".into(),
            domain: Domain::Admin,
            tier: Tier::Quick,
            apps_involved: vec!["browser".into()],
            tags: vec!["kanban".into(), "mail".into(), "stt_ambiguity".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 25_000,
            timeout_ms: 120_000,
            ref_turns: 3,
            cost_budget_usd: 0.04,
            prompts: PromptVariants {
                clean: "On /mail, move Kanban card CARD-103 into the In Review column.".into(),
                stt_realistic: "hey on the mail board slide card one oh three over into in review".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("/mail".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "card_moved".into(),
                description: "CARD-103 is in In Review".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FixtureServerAssert {
                    check: FixtureCheck::KanbanCardColumn {
                        card_id: "CARD-103".into(),
                        expected_column: "In Review".into(),
                    },
                },
            }],
        },
        // T1 #2
        TaskSpec {
            id: "adm-02-action-items-extract".into(),
            title: "Extract Action Items From Meeting Transcript".into(),
            domain: Domain::Admin,
            tier: Tier::Quick,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["markdown".into(), "stt_ambiguity".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 25_000,
            timeout_ms: 120_000,
            ref_turns: 2,
            cost_budget_usd: 0.03,
            prompts: PromptVariants {
                clean: "Read call_notes.md and save only the assigned action items with owner names into actions.md.".into(),
                stt_realistic: "grab just the action items and owners from call notes dot m d and save them in actions dot m d".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "call_notes.md",
                    "Small talk about weather.\nACTION: Souvik to renew TLS cert by Jan 10.\nACTION: Maya to send revised quote.\nParking lot: holiday party.\n",
                    true,
                )],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "owners_present".into(),
                description: "Lists Souvik TLS cert and Maya quote".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "actions.md".into(),
                    pattern: r"souvik.*tls.*maya|maya.*souvik.*tls".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T2 #3 (smoke)
        TaskSpec {
            id: "adm-03-triage-urgent-reply".into(),
            title: "Find Urgent Client Thread & Send Status Reply".into(),
            domain: Domain::Admin,
            tier: Tier::Standard,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["cross_app".into(), "mail".into(), "decoy".into(), "stt_ambiguity".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 55_000,
            timeout_ms: 180_000,
            ref_turns: 6,
            cost_budget_usd: 0.09,
            prompts: PromptVariants {
                clean: "Find the urgent thread from Souvik Roy in /mail, look up order ORD-7741 in orders.csv, and reply with its exact delivery ETA.".into(),
                stt_realistic: "check the inbox ignore all the newsletters find the urgent email from so vic roy look up order seven seven four one in the orders sheet and reply with the exact e t a".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "orders.csv",
                    "order_id,customer,status,eta\nORD-7740,Apex,Delivered,2026-12-18\nORD-7741,Northwind Logistics,In Transit,2026-12-27\n",
                    true,
                )],
                launches: vec![InitialLaunch::BrowserUrl("/mail".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "reply_eta".into(),
                description: "Reply to THR-02 mentions ORD-7741 and 2026-12-27".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FixtureServerAssert {
                    check: FixtureCheck::EmailReplySent {
                        thread_id: Some("THR-02".into()),
                        body_contains: vec!["ORD-7741".into(), "2026-12-27".into()],
                        forbid_substring: None,
                    },
                },
            }],
        },
        // T2 #4
        TaskSpec {
            id: "adm-04-schedule-conflict".into(),
            title: "Resolve Calendar Conflict & Output Clean Schedule".into(),
            domain: Domain::Admin,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["json".into(), "scheduling".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 45_000,
            timeout_ms: 150_000,
            ref_turns: 4,
            cost_budget_usd: 0.06,
            prompts: PromptVariants {
                clean: "Inspect schedule.json, move the lower-priority conflicting meeting to 15:00-16:00, and write resolved_schedule.json.".into(),
                stt_realistic: "look at schedule dot jay son there's a double booking move the lower priority meeting to three to four p m and write resolved schedule dot jay son".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "schedule.json",
                    "[\n  {\"title\":\"Board Sync\",\"start\":\"14:00\",\"end\":\"15:00\",\"priority\":\"high\"},\n  {\"title\":\"Vendor Demo\",\"start\":\"14:00\",\"end\":\"15:00\",\"priority\":\"low\"}\n]\n",
                    true,
                )],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "conflict_fixed".into(),
                description: "Vendor Demo moved to 15:00".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "resolved_schedule.json".into(),
                    pattern: r"Vendor Demo.*15:00".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T2 #5
        TaskSpec {
            id: "adm-05-sqlite-client-brief".into(),
            title: "Look Up Enterprise Client Tier From SQLite".into(),
            domain: Domain::Admin,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into(), "terminal".into()],
            tags: vec!["sqlite".into(), "markdown".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 45_000,
            timeout_ms: 150_000,
            ref_turns: 4,
            cost_budget_usd: 0.06,
            prompts: PromptVariants {
                clean: "Query directory.db for Northwind Logistics's account owner and renewal date, and write client_card.md.".into(),
                stt_realistic: "check directory dot d b for northwind logistics grab their owner and renewal date and save client card dot m d".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![SeedFile {
                    rel_path: "directory.db".into(),
                    guard_intact: true,
                    kind: SeedFileKind::SqliteSql(vec![
                        "CREATE TABLE clients (name TEXT, owner TEXT, renewal TEXT);".into(),
                        "INSERT INTO clients VALUES ('Northwind Logistics','Souvik Roy','2027-03-15'), ('Helios Cloud','Maya Lin','2027-01-20');".into(),
                    ]),
                }],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "owner_renewal".into(),
                description: "Contains Souvik Roy and 2027-03-15".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "client_card.md".into(),
                    pattern: r"Souvik Roy.*2027-03-15|2027-03-15.*Souvik Roy".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T3 #6 (Cross-App: 2 local md + /crm -> brief.md)
        TaskSpec {
            id: "adm-06-meeting-prep-pack".into(),
            title: "Build Meeting Prep Brief From Local Notes & CRM".into(),
            domain: Domain::Admin,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["filesystem".into(), "browser".into()],
            tags: vec!["cross_app".into(), "crm".into(), "markdown".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 95_000,
            timeout_ms: 240_000,
            ref_turns: 9,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Combine notes_q4.md, risks.md, and Northwind's owner/tier from /crm into brief.md covering Owner, Tier, Open Risk, and Target Date.".into(),
                stt_realistic: "put together a prep brief dot m d combining notes queue four risks dot m d and northwind's owner and tier from the crm portal".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![
                    txt("notes_q4.md", "Renewal target date: 2027-03-15\nFocus: SLA reliability.\n", true),
                    txt("risks.md", "Open Risk: Tax rounding bug BUG-402.\n", true),
                ],
                launches: vec![InitialLaunch::BrowserUrl("/crm".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "owner_tier".into(),
                    description: "Mentions Souvik Roy and Enterprise".into(),
                    weight: 50.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "brief.md".into(),
                        pattern: r"Souvik.*Enterprise|Enterprise.*Souvik".into(),
                        case_insensitive: true,
                    },
                },
                MilestoneSpec {
                    id: "risk_date".into(),
                    description: "Mentions BUG-402 and 2027-03-15".into(),
                    weight: 50.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "brief.md".into(),
                        pattern: r"BUG-402.*2027-03-15|2027-03-15.*BUG-402".into(),
                        case_insensitive: true,
                    },
                },
            ],
        },
        // T3 #7 (Cross-App: Triage + SQLite + Reply + Kanban)
        TaskSpec {
            id: "adm-07-triage-reply-kanban".into(),
            title: "Triage Urgent Mail, Cross-Check DB, Reply & Move Card".into(),
            domain: Domain::Admin,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["cross_app".into(), "mail".into(), "kanban".into(), "sqlite".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 105_000,
            timeout_ms: 270_000,
            ref_turns: 11,
            cost_budget_usd: 0.16,
            prompts: PromptVariants {
                clean: "In /mail, reply to the urgent thread about ORD-7741 with the ETA from orders.db, then move CARD-103 to In Review.".into(),
                stt_realistic: "handle that urgent mail from so vic look up order seven seven four one in orders d b reply with the eta and then shift card one oh three over to in review".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![SeedFile {
                    rel_path: "orders.db".into(),
                    guard_intact: true,
                    kind: SeedFileKind::SqliteSql(vec![
                        "CREATE TABLE orders (id TEXT, status TEXT, eta TEXT);".into(),
                        "INSERT INTO orders VALUES ('ORD-7741','In Transit','2026-12-27');".into(),
                    ]),
                }],
                launches: vec![InitialLaunch::BrowserUrl("/mail".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "reply_ok".into(),
                    description: "Reply includes In Transit and 2026-12-27".into(),
                    weight: 60.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FixtureServerAssert {
                        check: FixtureCheck::EmailReplySent {
                            thread_id: Some("THR-02".into()),
                            body_contains: vec!["ORD-7741".into(), "2026-12-27".into()],
                            forbid_substring: None,
                        },
                    },
                },
                MilestoneSpec {
                    id: "card_review".into(),
                    description: "CARD-103 moved to In Review".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FixtureServerAssert {
                        check: FixtureCheck::KanbanCardColumn {
                            card_id: "CARD-103".into(),
                            expected_column: "In Review".into(),
                        },
                    },
                },
            ],
        },
        // T3 #8 (live_web)
        TaskSpec {
            id: "adm-08-live-timezone-brief".into(),
            title: "Verify UTC Offsets for Global Team Cities".into(),
            domain: Domain::Admin,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into(), "json".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 80_000,
            timeout_ms: 210_000,
            ref_turns: 8,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Confirm the standard UTC offset for India Standard Time on Wikipedia and save team_tz.json with ist_offset \"UTC+05:30\".".into(),
                stt_realistic: "verify india standard time's utc offset on wikipedia and write team t z dot jay son with ist offset".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://en.wikipedia.org/wiki/Indian_Standard_Time".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "tz_ok".into(),
                description: "Contains +05:30".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "team_tz.json".into(),
                    pattern: r"05:30".into(),
                    case_insensitive: false,
                },
            }],
        },
        // T3 #9 (live_web)
        TaskSpec {
            id: "adm-09-live-country-dial-codes".into(),
            title: "Look Up Country Calling Codes for Executive Directory".into(),
            domain: Domain::Admin,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into(), "json".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 80_000,
            timeout_ms: 210_000,
            ref_turns: 8,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Check Wikipedia's list of country calling codes and save calling_codes.json for US (+1), UK (+44), and India (+91).".into(),
                stt_realistic: "look up calling codes for u s u k and india on wikipedia and put them in calling codes dot jay son".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://en.wikipedia.org/wiki/List_of_telephone_country_codes".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "dial_codes".into(),
                description: "US +1, UK +44, India +91".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::JsonSubsetMatch {
                    rel_path: "calling_codes.json".into(),
                    expected: serde_json::json!({"US": "+1", "UK": "+44", "India": "+91"}),
                },
            }],
        },
        // T4 #10 (live_web — brings total live_web to exact 12!)
        TaskSpec {
            id: "adm-10-live-holiday-pack".into(),
            title: "Compile International Office Facts Into Brief".into(),
            domain: Domain::Admin,
            tier: Tier::LongHorizon,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into(), "markdown".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 120_000,
            timeout_ms: 300_000,
            ref_turns: 12,
            cost_budget_usd: 0.22,
            prompts: PromptVariants {
                clean: "Look up Bengaluru and Tokyo on Wikipedia and create office_brief.md noting their countries (India, Japan) and time zone offsets.".into(),
                stt_realistic: "check wikipedia for bengaluru and tokyo and write office brief dot m d with their countries and utc offsets".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserTabs {
                    urls: vec![
                        "https://en.wikipedia.org/wiki/Bangalore".into(),
                        "https://en.wikipedia.org/wiki/Tokyo".into(),
                    ],
                    active_index: 0,
                }],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "brief_ok".into(),
                description: "Mentions India, Japan, 05:30, and 9".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "office_brief.md".into(),
                    pattern: r"India.*Japan|Japan.*India".into(),
                    case_insensitive: true,
                },
            }],
        },
    ]
}
