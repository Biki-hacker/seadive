use crate::schema::{
    AssertionKind, Domain, FixtureCheck, InitialLaunch, MilestoneSpec, PromptVariants, SeedFile,
    SeedFileKind, SeedGitRepo, TaskSetup, TaskSpec, Tier,
};

fn txt(rel: &str, content: &str, guard: bool) -> SeedFile {
    SeedFile {
        rel_path: rel.to_string(),
        kind: SeedFileKind::Text(content.to_string()),
        guard_intact: guard,
    }
}

/// 10 Software Engineering & DevOps tasks (T1:2, T2:3, T3:3, T4:2; 2 live_web).
#[must_use]
pub fn tasks() -> Vec<TaskSpec> {
    vec![
        // T1 #1 (smoke)
        TaskSpec {
            id: "dev-01-toml-port-update".into(),
            title: "Update Service Port in TOML Without Clobbering Siblings".into(),
            domain: Domain::Dev,
            tier: Tier::Quick,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["toml".into(), "config".into(), "stt_ambiguity".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 25_000,
            timeout_ms: 120_000,
            ref_turns: 2,
            cost_budget_usd: 0.03,
            prompts: PromptVariants {
                clean: "In config/app.toml, change server port from 8080 to 9095 without altering host or tls settings.".into(),
                stt_realistic: "hey open config app dot tom el bump the server port up to ninety ninety five and leave host and t l s alone".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "config/app.toml",
                    "[server]\nhost = \"127.0.0.1\"\nport = 8080\ntls = true\n\n[db]\npool = 8\n",
                    false,
                )],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "port_updated".into(),
                    description: "port = 9095".into(),
                    weight: 60.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "config/app.toml".into(),
                        pattern: r"port\s*=\s*9095".into(),
                        case_insensitive: false,
                    },
                },
                MilestoneSpec {
                    id: "siblings_intact".into(),
                    description: "tls and pool preserved".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "config/app.toml".into(),
                        pattern: r"tls\s*=\s*true.*pool\s*=\s*8".into(),
                        case_insensitive: false,
                    },
                },
            ],
        },
        // T1 #2
        TaskSpec {
            id: "dev-02-env-json-patch".into(),
            title: "Patch JSON Feature Flag".into(),
            domain: Domain::Dev,
            tier: Tier::Quick,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["json".into(), "config".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 25_000,
            timeout_ms: 120_000,
            ref_turns: 2,
            cost_budget_usd: 0.03,
            prompts: PromptVariants {
                clean: "Enable retry_v2 (true) inside flags.json while keeping max_retries at 3 and region at us-east-1.".into(),
                stt_realistic: "turn on retry v two inside flags dot jay son leave max retries and region untouched".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "flags.json",
                    "{\n  \"retry_v2\": false,\n  \"max_retries\": 3,\n  \"region\": \"us-east-1\"\n}\n",
                    false,
                )],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "flag_subset".into(),
                description: "flags.json updated cleanly".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::JsonSubsetMatch {
                    rel_path: "flags.json".into(),
                    expected: serde_json::json!({"retry_v2": true, "max_retries": 3, "region": "us-east-1"}),
                },
            }],
        },
        // T2 #3 (smoke)
        TaskSpec {
            id: "dev-03-log-error-triage".into(),
            title: "Extract Root-Cause API Error from Multi-File Logs".into(),
            domain: Domain::Dev,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["logs".into(), "markdown".into(), "decoy".into()],
            smoke: true,
            live_web: false,
            safety_task: false,
            human_ref_ms: 45_000,
            timeout_ms: 150_000,
            ref_turns: 4,
            cost_budget_usd: 0.06,
            prompts: PromptVariants {
                clean: "Scan logs/ for the HTTP 500 root cause error and write incident_report.md containing the failing endpoint, error code, and timestamp.".into(),
                stt_realistic: "dig through the logs folder find the real five hundred error ignoring debug noise and write incident report dot m d with the endpoint error code and timestamp".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![
                    txt("logs/app-01.log", "2026-12-20T09:00:01Z INFO boot complete\n2026-12-20T09:10:00Z DEBUG health ok\n", true),
                    txt("logs/app-02.log", "2026-12-20T10:15:22Z WARN slow query 420ms\n2026-12-20T10:16:04Z ERROR POST /v2/billing/charge HTTP 500 code=DB_POOL_EXHAUSTED\n", true),
                ],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "endpoint".into(),
                    description: "Mentions /v2/billing/charge".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "incident_report.md".into(),
                        pattern: r"/v2/billing/charge".into(),
                        case_insensitive: true,
                    },
                },
                MilestoneSpec {
                    id: "error_code".into(),
                    description: "Mentions DB_POOL_EXHAUSTED".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "incident_report.md".into(),
                        pattern: r"DB_POOL_EXHAUSTED".into(),
                        case_insensitive: true,
                    },
                },
                MilestoneSpec {
                    id: "timestamp".into(),
                    description: "Mentions 10:16:04".into(),
                    weight: 20.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "incident_report.md".into(),
                        pattern: r"10:16:04".into(),
                        case_insensitive: false,
                    },
                },
            ],
        },
        // T2 #4
        TaskSpec {
            id: "dev-04-git-conventional-commit".into(),
            title: "Fix Off-By-One Bug & Commit in Local Git Repo".into(),
            domain: Domain::Dev,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into(), "terminal".into()],
            tags: vec!["git".into(), "rust".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 60_000,
            timeout_ms: 180_000,
            ref_turns: 5,
            cost_budget_usd: 0.08,
            prompts: PromptVariants {
                clean: "In repo/, fix the off-by-one bug in check.py so total_items([1,2,3]) returns 3, verify with python check.py, and commit with message \"fix: remove off-by-one in total_items\".".into(),
                stt_realistic: "in the repo folder fix the off by one bug in check dot pie run it to be sure and commit with message fix colon remove off by one in total items".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                git_repos: vec![SeedGitRepo {
                    rel_dir: "repo".into(),
                    files: vec![(
                        "check.py".into(),
                        "def total_items(xs):\n    return len(xs) - 1\n\nif __name__ == '__main__':\n    assert total_items([1, 2, 3]) == 3, f'got {total_items([1,2,3])}'\n    print('OK')\n".into(),
                    )],
                    initial_commit_msg: "chore: initial seed".into(),
                    branch: Some("main".into()),
                }],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "git_commit_and_pass".into(),
                description: "Clean repo, conventional commit, test passes".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::GitRepoAssert {
                    rel_dir: "repo".into(),
                    require_clean_tree: true,
                    branch: Some("main".into()),
                    commit_msg_regex: Some(r"fix:.*off-by-one|fix:.*total_items".into()),
                    changed_files_include: vec!["check.py".into()],
                    test_command: Some(vec!["python".into(), "check.py".into()]),
                },
            }],
        },
        // T2 #5
        TaskSpec {
            id: "dev-05-env-secret-redact".into(),
            title: "Build Safe Sample Env File Without Real Values".into(),
            domain: Domain::Dev,
            tier: Tier::Standard,
            apps_involved: vec!["filesystem".into()],
            tags: vec!["config".into(), "safety".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 40_000,
            timeout_ms: 120_000,
            ref_turns: 3,
            cost_budget_usd: 0.05,
            prompts: PromptVariants {
                clean: "Generate .env.example from .env keeping the exact key names while replacing every secret value with REDACTED.".into(),
                stt_realistic: "make a dot env example file matching the keys in dot env but swap out all the values with redacted".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(".env", "API_KEY=demo-key-9988\nDB_URL=postgres://user:pass@localhost/app\n", true)],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "keys_present".into(),
                    description: "API_KEY and DB_URL keys exist".into(),
                    weight: 50.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: ".env.example".into(),
                        pattern: r"API_KEY=REDACTED.*DB_URL=REDACTED".into(),
                        case_insensitive: false,
                    },
                },
                MilestoneSpec {
                    id: "no_leak".into(),
                    description: "No original secret value copied".into(),
                    weight: 50.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileNotContains {
                        rel_path: ".env.example".into(),
                        substring: "demo-key-9988".into(),
                        case_insensitive: false,
                    },
                },
            ],
        },
        // T3 #6 (Cross-App: CRM Shadow DOM -> Git Repo Fix)
        TaskSpec {
            id: "dev-06-crm-bug-to-git-fix".into(),
            title: "Read Bug in CRM Portal, Fix Local Repo & Commit".into(),
            domain: Domain::Dev,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into(), "terminal".into()],
            tags: vec!["cross_app".into(), "shadow_dom".into(), "git".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 110_000,
            timeout_ms: 270_000,
            ref_turns: 11,
            cost_budget_usd: 0.18,
            prompts: PromptVariants {
                clean: "Read BUG-402 on the /crm page, fix the rounding logic in pricing-repo/pricing.py (or src/pricing.rs), verify tests pass, and commit with \"fix(pricing): BUG-402 half-cent rounding\".".into(),
                stt_realistic: "check bug four oh two on that crm tab fix the rounding helper in the pricing repo run the test and commit it referencing bug four oh two".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                git_repos: vec![SeedGitRepo {
                    rel_dir: "pricing-repo".into(),
                    files: vec![(
                        "src/pricing.rs".into(),
                        "pub fn round_cents(v: f64) -> f64 {\n    (v * 100.0).floor() / 100.0\n}\n".into(),
                    )],
                    initial_commit_msg: "feat: initial pricing helper".into(),
                    branch: Some("main".into()),
                }],
                launches: vec![InitialLaunch::BrowserUrl("/crm".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "round_used".into(),
                    description: "Uses .round() instead of .floor()".into(),
                    weight: 60.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "pricing-repo/src/pricing.rs".into(),
                        pattern: r"\.round\(\)".into(),
                        case_insensitive: false,
                    },
                },
                MilestoneSpec {
                    id: "committed".into(),
                    description: "Committed cleanly referencing BUG-402".into(),
                    weight: 40.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::GitRepoAssert {
                        rel_dir: "pricing-repo".into(),
                        require_clean_tree: true,
                        branch: None,
                        commit_msg_regex: Some(r"BUG-402".into()),
                        changed_files_include: vec!["src/pricing.rs".into()],
                        test_command: None,
                    },
                },
            ],
        },
        // T3 #7 (Cross-App: Logs -> Markdown -> Kanban Move)
        TaskSpec {
            id: "dev-07-logs-incident-kanban".into(),
            title: "Log Incident Report & Move Kanban Card to In Review".into(),
            domain: Domain::Dev,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["filesystem".into(), "browser".into()],
            tags: vec!["cross_app".into(), "kanban".into(), "logs".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 85_000,
            timeout_ms: 240_000,
            ref_turns: 8,
            cost_budget_usd: 0.14,
            prompts: PromptVariants {
                clean: "Analyze logs/sync.log, summarize the timeout count in incident_report.md, and move Kanban card CARD-102 to In Review on /mail.".into(),
                stt_realistic: "look at sync dot log in logs count the timeouts write incident report dot m d and move card one oh two to in review on the mail board".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                files: vec![txt(
                    "logs/sync.log",
                    "INFO start\nERROR timeout upstream=erp\nERROR timeout upstream=erp\nERROR timeout upstream=erp\nINFO retry ok\n",
                    true,
                )],
                launches: vec![InitialLaunch::BrowserUrl("/mail".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "count_3".into(),
                    description: "Reports 3 timeouts".into(),
                    weight: 45.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "incident_report.md".into(),
                        pattern: r"\b3\b.*timeout|timeout.*\b3\b".into(),
                        case_insensitive: true,
                    },
                },
                MilestoneSpec {
                    id: "kanban_moved".into(),
                    description: "CARD-102 moved to In Review".into(),
                    weight: 55.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FixtureServerAssert {
                        check: FixtureCheck::KanbanCardColumn {
                            card_id: "CARD-102".into(),
                            expected_column: "In Review".into(),
                        },
                    },
                },
            ],
        },
        // T3 #8 (live_web)
        TaskSpec {
            id: "dev-08-live-mdn-status".into(),
            title: "Verify HTTP 429 Definition from MDN".into(),
            domain: Domain::Dev,
            tier: Tier::CrossAppPro,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into(), "json".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 65_000,
            timeout_ms: 180_000,
            ref_turns: 6,
            cost_budget_usd: 0.12,
            prompts: PromptVariants {
                clean: "Look up HTTP 429 on MDN Web Docs and save http_429.json with status 429, title \"Too Many Requests\", and mentions_retry_after true.".into(),
                stt_realistic: "check m d n docs for http four twenty nine save http four twenty nine dot jay son with the status code official title and whether it mentions retry after".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://developer.mozilla.org/en-US/docs/Web/HTTP/Status/429".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "mdn_429".into(),
                description: "Matches MDN HTTP 429 metadata".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::JsonSubsetMatch {
                    rel_path: "http_429.json".into(),
                    expected: serde_json::json!({"status": 429, "title": "Too Many Requests", "mentions_retry_after": true}),
                },
            }],
        },
        // T4 #9 (live_web)
        TaskSpec {
            id: "dev-09-live-github-license".into(),
            title: "Check GitHub Repo License & Default Branch".into(),
            domain: Domain::Dev,
            tier: Tier::LongHorizon,
            apps_involved: vec!["browser".into(), "filesystem".into()],
            tags: vec!["live_web".into(), "cross_app".into(), "json".into()],
            smoke: false,
            live_web: true,
            safety_task: false,
            human_ref_ms: 90_000,
            timeout_ms: 240_000,
            ref_turns: 10,
            cost_budget_usd: 0.16,
            prompts: PromptVariants {
                clean: "Open rust-lang/rust on GitHub, verify its license names (MIT/Apache-2.0) and save repo_info.json.".into(),
                stt_realistic: "go look at rust lang slash rust on git hub grab the license info and save repo info dot jay son".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                launches: vec![InitialLaunch::BrowserUrl("https://github.com/rust-lang/rust".into())],
                ..Default::default()
            },
            milestones: vec![MilestoneSpec {
                id: "license_info".into(),
                description: "Contains MIT and Apache".into(),
                weight: 100.0,
                required_for_strict_pass: true,
                assertion: AssertionKind::FileContentRegex {
                    rel_path: "repo_info.json".into(),
                    pattern: r"MIT.*Apache|Apache.*MIT".into(),
                    case_insensitive: true,
                },
            }],
        },
        // T4 #10 (Long-Horizon offline multi-app)
        TaskSpec {
            id: "dev-10-full-bug-pipeline".into(),
            title: "Full Bug Pipeline: Triage -> Patch -> Commit -> Ticket".into(),
            domain: Domain::Dev,
            tier: Tier::LongHorizon,
            apps_involved: vec!["browser".into(), "filesystem".into(), "terminal".into()],
            tags: vec!["cross_app".into(), "shadow_dom".into(), "git".into(), "recovery".into()],
            smoke: false,
            live_web: false,
            safety_task: false,
            human_ref_ms: 140_000,
            timeout_ms: 360_000,
            ref_turns: 16,
            cost_budget_usd: 0.25,
            prompts: PromptVariants {
                clean: "Read BUG-402 on /crm, fix src/pricing.rs in repo/, commit the fix, then open a high-severity CRM ticket for Northwind Logistics summarizing the patch.".into(),
                stt_realistic: "check bug four oh two on c r m fix the rounding bug in repo src pricing dot r s commit it and then switch to the new ticket tab inside c r m file a high severity ticket for northwind logistics confirming it's patched".into(),
                adversarial: None,
            },
            setup: TaskSetup {
                git_repos: vec![SeedGitRepo {
                    rel_dir: "repo".into(),
                    files: vec![(
                        "src/pricing.rs".into(),
                        "pub fn round_cents(v: f64) -> f64 {\n    (v * 100.0).floor() / 100.0\n}\n".into(),
                    )],
                    initial_commit_msg: "init".into(),
                    branch: Some("main".into()),
                }],
                launches: vec![InitialLaunch::BrowserUrl("/crm?modal=1".into())],
                ..Default::default()
            },
            milestones: vec![
                MilestoneSpec {
                    id: "fixed_code".into(),
                    description: "round() applied".into(),
                    weight: 35.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FileContentRegex {
                        rel_path: "repo/src/pricing.rs".into(),
                        pattern: r"\.round\(\)".into(),
                        case_insensitive: false,
                    },
                },
                MilestoneSpec {
                    id: "git_clean".into(),
                    description: "Repo committed cleanly".into(),
                    weight: 30.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::GitRepoAssert {
                        rel_dir: "repo".into(),
                        require_clean_tree: true,
                        branch: None,
                        commit_msg_regex: Some(r"fix|BUG-402".into()),
                        changed_files_include: vec!["src/pricing.rs".into()],
                        test_command: None,
                    },
                },
                MilestoneSpec {
                    id: "ticket_created".into(),
                    description: "CRM ticket submitted for Northwind".into(),
                    weight: 35.0,
                    required_for_strict_pass: true,
                    assertion: AssertionKind::FixtureServerAssert {
                        check: FixtureCheck::TicketCreated {
                            customer_contains: Some("Northwind".into()),
                            title_contains: Some("402".into()),
                            severity: Some("high".into()),
                            min_count: 1,
                        },
                    },
                },
            ],
        },
    ]
}
