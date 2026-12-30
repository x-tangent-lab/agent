# `agent` Guide

This guide explains when to use each `agent` tier and provides practical recipes for both the Rust library (`x-tangent-lab-agent`) and the optional `agent` CLI. For the normative contract, see [`spec.md`](spec.md). For full CLI flags, config keys, JSONL wire formats, and CLI footprint tables, see [`reference/cli-and-jsonl.md`](reference/cli-and-jsonl.md).

---

## Quick Decision Guide

1. **You already supervise processes (sandbox, container, custom event loop) and want zero OS dependencies:**
   - Depend on `x-tangent-lab-agent` with `default-features = false` (or default `default = []`).
   - Drive `Session`, `Errand`, `Models`, `Permissions`, and `Cli::needs()` directly in pure sans-I/O Rust (`serde_json` only).
2. **You want ready-made Linux/macOS process supervision with deadlock-free I/O and process-group cleanup:**
   - Enable `--features run` and use `Run::start()`, `Run::terminal()`, `Run::status()`, `Run::models()`, `Run::sessions()`, and `Run::errand()`.
3. **You want JSON/TOML serialization of `Conversation`, `Event`, `Request`, `Permissions`, or session types without pulling the CLI:**
   - Enable `--features serde` (works with or without `run`).
4. **You want a standalone CLI (`agent run`, `agent terminal`, `agent status`, `agent models`, `agent sessions`, account errands) for scripts or non-Rust tools:**
   - Install with `cargo install x-tangent-lab-agent --features command` or download a prebuilt archive from GitHub Releases.

---

## Library Recipes

### Recipe 1 — One-shot prompt and interactive streaming chat (`--features run`)

One `Conversation` configuration drives both one-shot prompts (auto-denying asked permissions) and interactive multi-turn chats with streaming deltas, file diffs, questions, and mid-chat model switching.

```rust,no_run
use std::collections::BTreeMap;

use agent::{
    Cli, Content, Conversation, Covers, Decision, Error, Event, Message, Permissions, Request,
    Rule, Ruling, Run, Stream,
};

fn main() -> Result<(), Error> {
    let rules = vec![
        Rule { covers: Covers::Read(Some(".".into())), decision: Ruling::Allow },
        Rule { covers: Covers::Read(Some("secrets".into())), decision: Ruling::Deny },
        Rule {
            covers: Covers::Command(Some(vec!["cargo".into(), "test".into()])),
            decision: Ruling::Allow,
        },
    ];
    let chat = Run {
        conversation: Conversation {
            instructions: Some("Answer concisely.".into()),
            stream: Stream::Both,
            permissions: Permissions::Restricted {
                rules,
                search: false,
                subagents: false,
            },
            ..Conversation::default()
        },
        ..Run::new(Cli::ClaudeCode)
    };

    // One-shot run: closes stdin automatically when the turn ends.
    let one_shot = Run {
        prompt: Some("Run cargo test and summarize any failure.".into()),
        ..chat.clone()
    };
    let (_speaker, mut running) = one_shot.start()?;
    for event in &mut running {
        match event {
            Event::TextDelta(chunk) => print!("{chunk}"),
            Event::ToolCall { action, diffs, .. } => eprintln!("{action:?} ({} diffs)", diffs.len()),
            Event::Context(ctx) => eprintln!("context: {}/{}", ctx.used, ctx.size),
            _ => {}
        }
    }
    assert!(running.ended()?.success());

    // Interactive chat: multimodal input, mid-chat switches, permissions, and questions.
    let (speaker, mut running) = chat.start()?;
    speaker.ask(Request::SetModel("opus".into()));
    speaker.ask(Request::SetEffort("high".into()));
    speaker.ask(Request::Send(Message {
        content: vec![
            Content::Text("Inspect this screenshot.".into()),
            Content::image_bytes(b"\x89PNG\r\n\x1a\n", "image/png"),
        ],
    }));

    let mut speaker = Some(speaker);
    for event in &mut running {
        match event {
            Event::Permission { id, .. } => {
                if let Some(s) = &speaker {
                    s.ask(Request::Answer { request: id, decision: Decision::Deny });
                }
            }
            Event::Question { id, questions } => {
                if let Some(s) = &speaker {
                    let answers = questions
                        .into_iter()
                        .map(|q| (q.id, vec!["Yes".into()]))
                        .collect::<BTreeMap<_, _>>();
                    s.ask(Request::Reply { request: id, answers: Some(answers) });
                }
            }
            // Dropping Speaker lets in-flight turns finish and exits cleanly.
            Event::Ended(_) => speaker = None,
            _ => {}
        }
    }
    assert!(running.ended()?.success());
    Ok(())
}
```

### Recipe 2 — Dynamic caller-side permission policy

When static path/prefix/domain rules aren't enough (for example, glob matching, rate limiting, or runtime state checks), leave `rules` empty in `Mode::Chat` and decide every `Event::Permission` directly:

```rust,no_run
use agent::{Action, Cli, Conversation, Decision, Error, Event, Permissions, Request, Run};

fn main() -> Result<(), Error> {
    let run = Run {
        conversation: Conversation {
            permissions: Permissions::Restricted {
                rules: Vec::new(),
                search: false,
                subagents: false,
            },
            ..Conversation::default()
        },
        ..Run::new(Cli::Codex)
    };
    let (speaker, mut running) = run.start()?;
    speaker.ask(Request::Message("Inspect src/lib.rs".into()));

    let mut speaker = Some(speaker);
    for event in &mut running {
        match event {
            Event::Permission { id, action, .. } => {
                let decision = match action {
                    Action::Read(p) if p.extension().is_some_and(|e| e == "rs") => {
                        Decision::AllowAlways
                    }
                    _ => Decision::Deny,
                };
                if let Some(s) = &speaker {
                    s.ask(Request::Answer { request: id, decision });
                }
            }
            Event::Ended(_) => speaker = None,
            _ => {}
        }
    }
    running.ended()?;
    Ok(())
}
```

### Recipe 3 — MCP servers, structured JSON output, sessions, models, and status

```rust,no_run
use std::collections::BTreeMap;

use agent::{Cli, Conversation, Error, McpServer, Operation, Outcome, Run};
use serde_json::json;

fn main() -> Result<(), Error> {
    let mut mcp_servers = BTreeMap::new();
    mcp_servers.insert(
        "docs".into(),
        McpServer::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "@example/docs-mcp".into()],
            env: BTreeMap::from([("DOCS_MODE".into(), "readonly".into())]),
        },
    );

    let run = Run {
        home: Some("agents/reviewer".into()),
        conversation: Conversation {
            model: Some("gpt-6.2-sol".into()),
            effort: Some("medium".into()),
            mcp_servers,
            output_schema: Some(json!({
                "type": "object",
                "required": ["approved", "summary"],
                "properties": {
                    "approved": {"type": "boolean"},
                    "summary": {"type": "string"}
                }
            })),
            ..Conversation::default()
        },
        ..Run::new(Cli::Codex)
    };

    let status = run.status();
    println!("installed={} auth={:?}", status.installed, status.auth);

    for model in run.models()? {
        println!("{} ({:?})", model.id, model.efforts);
    }

    for session in run.sessions()? {
        let files = run.session_files(&session.id)?;
        let transcript = run.session_read(&session.id)?;
        println!("{} ({} turns, {} B)", session.id, transcript.turns.len(), files.size_bytes);
    }

    if let Outcome::Limits(limits) = run.errand(Operation::Read)?.ended()? {
        for limit in limits {
            println!("{:?}: {:.0}% used", limit.covers, limit.used * 100.0);
        }
    }
    Ok(())
}
```

### Recipe 4 — Pure sans-I/O embedding (`default = []`)

When supervising processes yourself, use `Session::arguments()`, `Session::files()`, `Session::opening()`, `Session::send()`, and `Session::read()`, plus `Cli::needs()` to configure egress allowlists, home scrubbing, and no-update env vars:

```rust
use std::path::Path;

use agent::{Cli, Conversation, Event, Mode, Session};

let mut session = Session::new(
    Cli::ClaudeCode,
    Mode::OneShot,
    &Conversation::default(),
    Path::new("/work"),
);
let _args = session.arguments();
let _to_stdin = session.message("Hello");
let reading = session.read(
    b"{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s1\"}\n\
      {\"type\":\"result\",\"subtype\":\"success\",\"usage\":{\"input_tokens\":5,\"output_tokens\":2}}\n",
);
assert!(matches!(reading.events.first(), Some(Event::Conversation(id)) if id == "s1"));
assert!(session.done_writing());
```

---

## CLI Recipes (`--features command`)

```console
# Layer a TOML config with short flags or bare key=value overrides:
$ agent run -c agent.toml -p "Fix the typo in lib.rs" -m haiku

# Fork an existing session and inspect it in the CLI's native TUI:
$ agent terminal -c agent.toml -r 019a --fork-session

# Offline status, model catalog, and saved session inspection:
$ agent status cli=claude-code
$ agent models cli=codex
$ agent sessions list -c agent.toml
$ agent sessions read -c agent.toml id=019a
$ agent sessions files -c agent.toml id=019a
$ agent sessions fork -c agent.toml id=019a
$ agent sessions delete -c agent.toml id=019a

# Check merged config provenance or generate shell completions:
$ agent run -c agent.toml --print-config
$ agent --completions zsh
```
