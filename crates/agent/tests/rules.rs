//! What the rules decide for an action: the matching of paths, commands,
//! domains and MCP tools, and the strictest rule winning whatever the
//! order of the rules.

use std::path::Path;

use agent::{Action, Covers, Permissions, Rule, Ruling};

const FOLDER: &str = "/work";

fn rule(covers: Covers, decision: Ruling) -> Rule {
    Rule { covers, decision }
}

fn words(command: &str) -> Option<Vec<String>> {
    Some(command.split(' ').map(String::from).collect())
}

/// What these rules decide for each action, in each order of the rules.
fn decided(rules: &[Rule], search: bool, actions: &[(Action, Ruling)]) {
    let mut orders = vec![rules.to_vec()];
    orders.push(rules.iter().rev().cloned().collect());
    for turned in 1..rules.len() {
        let mut order = rules.to_vec();
        order.rotate_left(turned);
        orders.push(order);
    }
    for rules in orders {
        let permissions = Permissions::Restricted {
            rules: rules.clone(),
            search,
            subagents: false,
        };
        for (action, expected) in actions {
            let ruling = permissions.decide(action, Path::new(FOLDER));
            assert_eq!(ruling, *expected, "{action:?} under {rules:?}");
        }
    }
}

#[test]
fn a_path_covers_what_it_names_and_what_lies_in_it_by_whole_names() {
    let rules = [
        rule(Covers::Read(Some(".".into())), Ruling::Allow),
        rule(Covers::Read(Some("secrets".into())), Ruling::Deny),
        rule(Covers::Read(Some("/etc/hosts".into())), Ruling::Allow),
        rule(Covers::Write(Some("src".into())), Ruling::Allow),
        rule(Covers::Write(Some("src/generated".into())), Ruling::Ask),
    ];
    let read = |path: &str| Action::Read(path.into());
    let write = |paths: &[&str]| Action::Write(paths.iter().map(Into::into).collect());
    decided(
        &rules,
        false,
        &[
            (read("/work/notes.md"), Ruling::Allow),
            (read("notes.md"), Ruling::Allow),
            (read("/work/secrets"), Ruling::Deny),
            (read("/work/secrets/key"), Ruling::Deny),
            (read("/work/./secrets/../secrets/key"), Ruling::Deny),
            // A name that only starts like the one of a rule is not in it.
            (read("/work/secrets-public"), Ruling::Allow),
            (read("/workshop/notes.md"), Ruling::Ask),
            (read("/work/../etc/passwd"), Ruling::Ask),
            (read("/etc/hosts"), Ruling::Allow),
            (read("/etc/hosts.allow"), Ruling::Ask),
            // Reading does not allow writing.
            (write(&["/work/notes.md"]), Ruling::Ask),
            (write(&["/work/src/main.rs"]), Ruling::Allow),
            (write(&["/work/src/generated/a.rs"]), Ruling::Ask),
            // A write is allowed only when all its files are.
            (write(&["src/a.rs", "src/b.rs"]), Ruling::Allow),
            (write(&["src/a.rs", "/tmp/b.rs"]), Ruling::Ask),
            (write(&[]), Ruling::Ask),
            // An empty read or write path is not the folder of the conversation.
            (read(""), Ruling::Ask),
            (write(&[""]), Ruling::Ask),
            (write(&["src/a.rs", ""]), Ruling::Ask),
        ],
    );
    let untargeted = [
        rule(Covers::Read(None), Ruling::Allow),
        rule(Covers::Write(None), Ruling::Allow),
    ];
    decided(
        &untargeted,
        false,
        &[
            (read(""), Ruling::Allow),
            (write(&[""]), Ruling::Allow),
            (write(&[]), Ruling::Ask),
        ],
    );
}

#[test]
fn looking_through_a_folder_counts_what_is_denied_or_asked_in_it() {
    let rules = [
        rule(Covers::Read(Some(".".into())), Ruling::Allow),
        rule(Covers::Read(Some("secrets".into())), Ruling::Deny),
        rule(Covers::Read(Some("docs/drafts".into())), Ruling::Ask),
        rule(Covers::Read(Some("/opt/tools".into())), Ruling::Allow),
    ];
    let look = |path: &str| Action::Look(path.into());
    decided(
        &rules,
        false,
        &[
            (look("/work"), Ruling::Deny),
            (look("/work/src"), Ruling::Allow),
            (look("/work/docs"), Ruling::Ask),
            (look("/work/secrets/old"), Ruling::Deny),
            // An allowed folder in it does not allow the one above.
            (look("/opt"), Ruling::Ask),
            (look("/opt/tools"), Ruling::Allow),
        ],
    );
}

#[test]
fn a_command_is_covered_by_its_first_words_only_when_it_is_plain() {
    let rules = [
        rule(Covers::Command(words("git status")), Ruling::Allow),
        rule(Covers::Command(words("git")), Ruling::Ask),
        rule(Covers::Command(words("rm")), Ruling::Deny),
        rule(Covers::Command(words("cargo test")), Ruling::Allow),
    ];
    let run = |line: &str| Action::Command(line.into());
    let plain = [
        ("cargo test", Ruling::Allow),
        ("cargo test --package agent", Ruling::Allow),
        ("cargo  test\t-q", Ruling::Allow),
        ("'cargo' \"test\"", Ruling::Allow),
        ("cargo test 'a b' \"c d\"", Ruling::Allow),
        ("car\\go test", Ruling::Allow),
        ("cargo testing", Ruling::Ask),
        ("cargo", Ruling::Ask),
        // Both rules of git cover it: the strictest decides.
        ("git status", Ruling::Ask),
        ("git log", Ruling::Ask),
        ("rm -r build", Ruling::Deny),
        ("ls", Ruling::Ask),
    ];
    // Lines that a shell reads as more than words: no rule with words
    // covers them, so they are asked, whatever their first words.
    let more = [
        "cargo test && rm -r build",
        "cargo test; rm -r build",
        "cargo test | tee out",
        "cargo test > out",
        "cargo test < in",
        "cargo test $(rm -r build)",
        "cargo test `rm -r build`",
        "cargo test \"$HOME\"",
        "cargo test \"`id`\"",
        "cargo test $HOME",
        "cargo test ~",
        "cargo test *",
        "cargo test {a,b}",
        "cargo test # comment",
        "cargo test &",
        "cargo test\nrm -r build",
        "cargo test \\\nrm",
        "RUSTFLAGS=x cargo test",
        "cargo test 'unclosed",
        "cargo test \"unclosed",
        "",
        "   ",
    ];
    let mut actions: Vec<(Action, Ruling)> = (plain.iter())
        .map(|(line, ruling)| (run(line), *ruling))
        .collect();
    actions.extend(more.iter().map(|line| (run(line), Ruling::Ask)));
    decided(&rules, false, &actions);

    // A rule that has no words covers every command, plain or not.
    let all = [rule(Covers::Command(None), Ruling::Allow)];
    let every: Vec<(Action, Ruling)> = (more.iter().chain(plain.iter().map(|(line, _)| line)))
        .map(|line| (run(line), Ruling::Allow))
        .collect();
    decided(&all, false, &every);

    // Beside a rule that denies or asks for some words, a command that is
    // not plain is asked: it may run those words.
    let wary = [
        rule(Covers::Command(None), Ruling::Allow),
        rule(Covers::Command(words("rm")), Ruling::Deny),
    ];
    let actions = [
        (run("ls -l"), Ruling::Allow),
        (run("rm -r build"), Ruling::Deny),
        (run("true && rm -r build"), Ruling::Ask),
        (run("ls | wc -l"), Ruling::Ask),
    ];
    decided(&wary, false, &actions);
    let closed = [
        rule(Covers::Command(None), Ruling::Deny),
        rule(Covers::Command(words("rm")), Ruling::Ask),
    ];
    decided(&closed, false, &[(run("ls | wc -l"), Ruling::Deny)]);

    // An empty command word list constructed in Rust fails closed and matches nothing.
    let empty_words = [rule(Covers::Command(Some(Vec::new())), Ruling::Allow)];
    decided(
        &empty_words,
        false,
        &[
            (run("cargo test"), Ruling::Ask),
            (run("cargo test && ls"), Ruling::Ask),
        ],
    );
    let empty_deny = [
        rule(Covers::Command(None), Ruling::Allow),
        rule(Covers::Command(Some(Vec::new())), Ruling::Deny),
    ];
    decided(
        &empty_deny,
        false,
        &[
            (run("cargo test"), Ruling::Allow),
            (run("cargo test && ls"), Ruling::Allow),
        ],
    );
}

#[test]
fn a_domain_covers_itself_and_its_subdomains_and_nothing_else() {
    let rules = [
        rule(Covers::Fetch(Some("example.org".into())), Ruling::Allow),
        rule(Covers::Fetch(Some("ads.example.org".into())), Ruling::Deny),
    ];
    let fetch = |url: &str| Action::Fetch(url.into());
    decided(
        &rules,
        false,
        &[
            (fetch("https://example.org/page"), Ruling::Allow),
            (fetch("https://EXAMPLE.org"), Ruling::Allow),
            (fetch("http://docs.example.org:8080/a?b#c"), Ruling::Allow),
            (fetch("https://user@example.org/"), Ruling::Allow),
            (fetch("https://ads.example.org/x"), Ruling::Deny),
            (fetch("https://ads.example.org./x"), Ruling::Deny),
            (fetch("https://deep.ads.example.org/x"), Ruling::Deny),
            (fetch("https://badexample.org/"), Ruling::Ask),
            (fetch("https://example.org.evil.net/"), Ruling::Ask),
            (fetch("https://evil.net/?example.org"), Ruling::Ask),
            (fetch("https://example.org@evil.net/"), Ruling::Ask),
            // What programs read in different ways is asked.
            (fetch("https://evil.net\\@example.org/"), Ruling::Ask),
            (fetch("https://example.org\\.evil.net/"), Ruling::Ask),
            (fetch("https://user@evil.net@example.org/"), Ruling::Ask),
            (fetch("https://[example.org]evil.net/"), Ruling::Ask),
            (fetch("https://[example.org/"), Ruling::Ask),
            (fetch("https://example.org../"), Ruling::Ask),
            (fetch("https://evil.net example.org/"), Ruling::Ask),
            (fetch("https://example.org/\n"), Ruling::Ask),
            (fetch("example.org"), Ruling::Ask),
            (fetch(""), Ruling::Ask),
        ],
    );

    // Beside a rule that denies a domain, a trailing dot still hits that
    // rule, and an ambiguous URL is asked rather than allowed by a rule
    // that has no domain.
    let wary = [
        rule(Covers::Fetch(None), Ruling::Allow),
        rule(Covers::Fetch(Some("ads.example.org".into())), Ruling::Deny),
    ];
    decided(
        &wary,
        false,
        &[
            (fetch("https://example.org/page"), Ruling::Allow),
            (fetch("https://ads.example.org./x"), Ruling::Deny),
            (fetch("https://ads.example.org\\@example.org/"), Ruling::Ask),
            (
                fetch("https://user@ads.example.org@example.org/"),
                Ruling::Ask,
            ),
            (fetch("https://[example.org]evil.net/"), Ruling::Ask),
        ],
    );

    // An empty or bare-dot fetch domain matches nothing.
    let empty_domain = [
        rule(Covers::Fetch(Some(String::new())), Ruling::Allow),
        rule(Covers::Fetch(Some(".".into())), Ruling::Allow),
    ];
    decided(
        &empty_domain,
        false,
        &[(fetch("https://example.org/"), Ruling::Ask)],
    );
}

#[test]
fn an_mcp_rule_covers_a_server_or_one_tool_of_it() {
    let rules = [
        rule(
            Covers::Mcp {
                server: Some("docs".into()),
                tool: None,
            },
            Ruling::Allow,
        ),
        rule(
            Covers::Mcp {
                server: Some("docs".into()),
                tool: Some("delete".into()),
            },
            Ruling::Deny,
        ),
    ];
    let mcp = |server: &str, tool: &str| Action::Mcp {
        server: server.into(),
        tool: tool.into(),
    };
    decided(
        &rules,
        false,
        &[
            (mcp("docs", "search"), Ruling::Allow),
            (mcp("docs", "delete"), Ruling::Deny),
            (mcp("mail", "search"), Ruling::Ask),
            // An unknown tool on a server with a denied tool is asked, not allowed.
            (mcp("docs", ""), Ruling::Ask),
            (mcp("", "search"), Ruling::Ask),
            (mcp("", ""), Ruling::Ask),
        ],
    );
    let allow_docs = [
        rule(
            Covers::Mcp {
                server: Some("docs".into()),
                tool: None,
            },
            Ruling::Allow,
        ),
        rule(
            Covers::Mcp {
                server: Some("mail".into()),
                tool: Some("delete".into()),
            },
            Ruling::Deny,
        ),
    ];
    decided(&allow_docs, false, &[(mcp("docs", ""), Ruling::Allow)]);
}

#[test]
fn what_no_rule_covers_is_asked_and_a_search_is_allowed_or_denied() {
    let actions = |search: Ruling| {
        vec![
            (Action::Read("/work/a".into()), Ruling::Ask),
            (Action::Look("/work".into()), Ruling::Ask),
            (Action::Write(vec!["/work/a".into()]), Ruling::Ask),
            (Action::Command("ls".into()), Ruling::Ask),
            (Action::Fetch("https://example.org".into()), Ruling::Ask),
            (
                Action::Mcp {
                    server: "docs".into(),
                    tool: "search".into(),
                },
                Ruling::Ask,
            ),
            (Action::Other("generate_image".into()), Ruling::Ask),
            (Action::Search("plover".into()), search),
        ]
    };
    decided(&[], false, &actions(Ruling::Deny));
    decided(&[], true, &actions(Ruling::Allow));
    for (action, _) in actions(Ruling::Allow) {
        let ruling = Permissions::Everything.decide(&action, Path::new(FOLDER));
        assert_eq!(ruling, Ruling::Allow, "{action:?}");
    }
}

#[cfg(feature = "serde")]
#[test]
fn public_types_round_trip_through_pure_serde() {
    use agent::{Cli, Conversation, Event, Limit, Link, Mode, Operation, Outcome, Usage};

    let perms = Permissions::Restricted {
        rules: vec![
            rule(Covers::Read(Some(".".into())), Ruling::Allow),
            rule(Covers::Write(None), Ruling::Deny),
            rule(Covers::Command(words("cargo test")), Ruling::Allow),
            rule(Covers::Fetch(Some("example.org".into())), Ruling::Allow),
            rule(
                Covers::Mcp {
                    server: Some("docs".into()),
                    tool: Some("search".into()),
                },
                Ruling::Ask,
            ),
        ],
        search: true,
        subagents: true,
    };
    let encoded = serde_json::to_string(&perms).unwrap();
    assert_eq!(
        serde_json::from_str::<Permissions>(&encoded).unwrap(),
        perms
    );
    assert_eq!(
        serde_json::from_str::<Permissions>("{}").unwrap(),
        Permissions::default()
    );

    let everything = serde_json::to_string(&Permissions::Everything).unwrap();
    assert_eq!(everything, "\"everything\"");
    assert_eq!(
        serde_json::from_str::<Permissions>(&everything).unwrap(),
        Permissions::Everything
    );

    let mut mcp_servers = std::collections::BTreeMap::new();
    mcp_servers.insert(
        "docs".into(),
        agent::McpServer::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "@example/docs".into()],
            env: std::collections::BTreeMap::from([("TOKEN".into(), "x".into())]),
        },
    );
    mcp_servers.insert(
        "api".into(),
        agent::McpServer::Http {
            url: "https://example.com/mcp".into(),
            headers: std::collections::BTreeMap::from([(
                "Authorization".into(),
                "Bearer y".into(),
            )]),
        },
    );
    let conv = Conversation {
        resume: Some("abc".into()),
        fork: true,
        instructions: Some("Brief.".into()),
        model: Some("haiku".into()),
        effort: Some("low".into()),
        stream: agent::Stream::Both,
        mcp_servers,
        output_schema: Some(serde_json::json!({"type": "object"})),
        permissions: perms,
        used: Usage {
            input: 10,
            cached: 4,
            stored: 2,
            output: 3,
        },
    };
    let encoded = serde_json::to_string(&conv).unwrap();
    assert_eq!(
        serde_json::from_str::<Conversation>(&encoded).unwrap(),
        conv
    );

    for cli in [Cli::ClaudeCode, Cli::Codex, Cli::Antigravity] {
        let s = serde_json::to_string(&cli).unwrap();
        assert_eq!(serde_json::from_str::<Cli>(&s).unwrap(), cli);
    }
    for mode in [Mode::OneShot, Mode::Chat] {
        let s = serde_json::to_string(&mode).unwrap();
        assert_eq!(serde_json::from_str::<Mode>(&s).unwrap(), mode);
    }
    for op in [Operation::SignIn, Operation::Read, Operation::SignOut] {
        let s = serde_json::to_string(&op).unwrap();
        assert_eq!(serde_json::from_str::<Operation>(&s).unwrap(), op);
    }
    let link = Link {
        url: "https://example.org".into(),
        code: Some("ABCD".into()),
    };
    assert_eq!(
        serde_json::from_str::<Link>(&serde_json::to_string(&link).unwrap()).unwrap(),
        link
    );
    let outcome = Outcome::Limits(vec![Limit {
        covers: Some("Plan".into()),
        window_minutes: Some(300),
        used: 0.25,
        resets_at: Some(1_796_000_000),
    }]);
    assert_eq!(
        serde_json::from_str::<Outcome>(&serde_json::to_string(&outcome).unwrap()).unwrap(),
        outcome
    );
    let model = agent::ModelInfo {
        id: "gpt-6.2-sol".into(),
        name: Some("GPT-6.2-Sol".into()),
        description: Some("Fast".into()),
        efforts: vec!["low".into(), "high".into()],
        default_effort: Some("low".into()),
        is_default: true,
    };
    assert_eq!(
        serde_json::from_str::<agent::ModelInfo>(&serde_json::to_string(&model).unwrap()).unwrap(),
        model
    );
    let status = agent::CliStatus {
        cli: Cli::ClaudeCode,
        program: "claude".into(),
        installed: true,
        version: Some("2.1.337 (Claude Code)".into()),
        auth: agent::AuthMode::ApiKey {
            source: Some("ANTHROPIC_API_KEY".into()),
            warning: agent::API_KEY_WARNING.into(),
        },
    };
    assert_eq!(
        serde_json::from_str::<agent::CliStatus>(&serde_json::to_string(&status).unwrap()).unwrap(),
        status
    );
    let transcript = agent::Transcript {
        info: agent::SessionInfo {
            id: "s1".into(),
            title: Some("Demo".into()),
            cwd: Some("/work".into()),
            created_at: Some(1_796_000_000),
            updated_at: Some(1_796_000_010),
            size_bytes: Some(128),
        },
        turns: vec![agent::Turn {
            user: Some(agent::Message::text("hi")),
            events: vec![Event::Text("hello".into())],
        }],
    };
    assert_eq!(
        serde_json::from_str::<agent::Transcript>(&serde_json::to_string(&transcript).unwrap())
            .unwrap(),
        transcript
    );
    let files = agent::SessionFiles {
        id: "s1".into(),
        paths: vec!["/home/.claude/projects/p/s1.jsonl".into()],
        size_bytes: 128,
    };
    assert_eq!(
        serde_json::from_str::<agent::SessionFiles>(&serde_json::to_string(&files).unwrap())
            .unwrap(),
        files
    );
    for stream in [
        agent::Stream::Blocks,
        agent::Stream::Deltas,
        agent::Stream::Both,
    ] {
        let s = serde_json::to_string(&stream).unwrap();
        assert_eq!(serde_json::from_str::<agent::Stream>(&s).unwrap(), stream);
    }
    for event in [
        Event::TextDelta("he".into()),
        Event::ThinkingDelta("hm".into()),
        Event::Cancelled {
            request: "p1".into(),
        },
        Event::Ended(agent::End::SessionNotFound("missing".into())),
        Event::Ended(agent::End::AuthRequired("sign in".into())),
        Event::Context(agent::Context {
            used: 4_000,
            size: 200_000,
        }),
        Event::Plan(agent::Plan {
            explanation: Some("Working".into()),
            steps: vec![agent::Step {
                description: "Test".into(),
                status: agent::StepStatus::InProgress,
            }],
        }),
        Event::Question {
            id: "q1".into(),
            questions: vec![agent::Question {
                id: "choice".into(),
                header: Some("Mode".into()),
                prompt: "Pick one".into(),
                options: vec![agent::QuestionOption {
                    label: "Fast".into(),
                    description: Some("Quick run".into()),
                }],
                multi_select: false,
                secret: false,
            }],
        },
        Event::ToolCall {
            id: "t1".into(),
            action: Action::Write(vec!["a.rs".into()]),
            name: "Edit".into(),
            input: serde_json::json!({"file_path": "a.rs"}),
            diffs: vec![agent::Diff {
                path: "a.rs".into(),
                old: Some("a".into()),
                new: Some("b".into()),
                patch: None,
            }],
        },
    ] {
        assert_eq!(
            serde_json::from_str::<Event>(&serde_json::to_string(&event).unwrap()).unwrap(),
            event
        );
    }
    #[cfg(feature = "run")]
    {
        use agent::Request;
        use std::collections::BTreeMap;
        let reply = Request::Reply {
            request: "q1".into(),
            answers: Some(BTreeMap::from([("choice".into(), vec!["Fast".into()])])),
        };
        assert_eq!(
            serde_json::from_str::<Request>(&serde_json::to_string(&reply).unwrap()).unwrap(),
            reply
        );
        let declined: Request = serde_json::from_str(r#"{"reply":{"request":"q1"}}"#).unwrap();
        assert_eq!(
            declined,
            Request::Reply {
                request: "q1".into(),
                answers: None,
            }
        );
        let send = Request::Send(agent::Message {
            content: vec![
                agent::Content::Text("Look".into()),
                agent::Content::image_bytes(b"abc", "image/png"),
            ],
        });
        assert_eq!(
            serde_json::from_str::<Request>(&serde_json::to_string(&send).unwrap()).unwrap(),
            send
        );
        for req in [
            Request::SetModel("opus".into()),
            Request::SetEffort("high".into()),
        ] {
            assert_eq!(
                serde_json::from_str::<Request>(&serde_json::to_string(&req).unwrap()).unwrap(),
                req
            );
        }
    }
}
