# agent

[![CI](https://github.com/x-tangent-lab/agent/actions/workflows/ci.yml/badge.svg)](https://github.com/x-tangent-lab/agent/actions/workflows/ci.yml)
[![Crates.io](https://img.shields.io/crates/v/x-tangent-lab-agent)](https://crates.io/crates/x-tangent-lab-agent)
[![docs.rs](https://img.shields.io/docsrs/x-tangent-lab-agent)](https://docs.rs/x-tangent-lab-agent)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-0f766e)](https://github.com/x-tangent-lab/agent/blob/main/LICENSE-MIT)

Speak to the CLI of a coding agent through one interface — **Claude Code** (`claude`), **Codex** (`codex`), or **Antigravity** (`agy`) — with a pure sans-I/O protocol core, centralized ask-everything permissions, an optional Linux/macOS process-group runner, and an optional `agent` CLI powered by [`clic`](https://github.com/x-tangent-lab/clic).

![agent architecture](https://raw.githubusercontent.com/x-tangent-lab/agent/main/docs/architecture.svg)

## Install

```toml
# Pure sans-I/O protocol core (`serde_json` only, zero OS dependencies):
[dependencies]
agent = { package = "x-tangent-lab-agent", version = "0.1.0" }

# With Linux/macOS process supervision and optional `serde`:
# agent = { package = "x-tangent-lab-agent", version = "0.1.0", features = ["run", "serde"] }
```

```bash
cargo install x-tangent-lab-agent --features command
```

Prebuilt Linux (`x86_64-unknown-linux-musl`) and macOS (`aarch64-apple-darwin`) CLI binaries are attached to [GitHub Releases](https://github.com/x-tangent-lab/agent/releases). The sans-I/O core builds anywhere; `--features run` and `--features command` support Linux 5.3+ and macOS.

## Quick Start

### 1. One-shot prompts, streaming chats, and unified permission rules

One TOML file serves both one-shot runs (adding `prompt=...`) and interactive JSONL chats (omitting `prompt`). Every CLI is forced into ask-before-everything mode and evaluated against one order-independent policy (`Deny > Ask > Allow`, empty rules allow nothing).

```toml
# agent.toml
cli = "claude-code"

[conversation]
instructions = "Answer concisely."
# Deliver incremental deltas as they arrive AND complete blocks once finished.
stream = "both"

# Allow reading the workspace except `secrets/`, allow plain `cargo test`,
# and ask before everything else (auto-denied in one-shot mode).
[conversation.permissions.rules.folder]
kind = "read"
path = "."
decision = "allow"

[conversation.permissions.rules.secrets]
kind = "read"
path = "secrets"
decision = "deny"

[conversation.permissions.rules.tests]
kind = "command"
command = "cargo test"
decision = "allow"
```

```console
$ agent run -c agent.toml -p "Fix the typo in lib.rs" -m haiku
{"conversation":"0b0d"}
{"tool-call":{"id":"t1","action":{"write":["lib.rs"]},"name":"Edit","input":{"file_path":"lib.rs","old_string":"teh","new_string":"the"},"diffs":[{"path":"lib.rs","old":"teh","new":"the"}]}}
{"tool-result":{"id":"t1","output":"ok","failed":false}}
{"text-delta":"Fixed."}
{"text":"Fixed."}
{"usage":{"input":1240,"cached":900,"stored":0,"output":18}}
{"context":{"used":1240,"size":200000}}
{"ended":"done"}

$ agent status cli=claude-code
{"cli":"claude-code","program":"claude","installed":true,"version":"2.1.337 (Claude Code)","auth":"subscription"}

$ agent models cli=codex
[{"id":"gpt-6.2-sol","name":"GPT-6.2-Sol","efforts":["low","medium","high","xhigh","max"],"default_effort":"medium","is_default":true}]

$ agent sessions list -c agent.toml
[{"id":"0b0d","title":"Fix the typo in lib.rs","cwd":"/work","updated_at":1796119210,"size_bytes":4096}]
```

<details>
<summary>The same in Rust (compiled by <code>cargo test --all-features --doc</code>)</summary>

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

    // One-shot run: auto-denies asked permissions and closes stdin on turn end.
    let one_shot = Run {
        prompt: Some("Fix the typo in lib.rs".into()),
        ..chat.clone()
    };
    let (_speaker, mut running) = one_shot.start()?;
    for event in &mut running {
        if let Event::TextDelta(chunk) = event {
            print!("{chunk}");
        }
    }
    assert!(running.ended()?.success());

    // Interactive chat: multimodal messages, mid-chat switches, permissions, and questions.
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
                        .map(|q| (q.id, vec!["Linux".into()]))
                        .collect::<BTreeMap<_, _>>();
                    s.ask(Request::Reply { request: id, answers: Some(answers) });
                }
            }
            Event::Ended(_) => speaker = None,
            _ => {}
        }
    }
    assert!(running.ended()?.success());
    Ok(())
}
```

</details>

### 2. Pure sans-I/O translation (`Session`, `Models`, `Needs`)

Supervise processes yourself with zero OS dependencies (`default = []`). `cargo test --all-features --doc` executes this example directly.

```rust
use std::path::Path;

use agent::{
    Action, Cli, Content, Context, Conversation, Covers, Decision, End, Event, Message, Mode,
    Models, Permissions, Rule, Ruling, Session, Stream,
};

let rules = vec![Rule {
    covers: Covers::Command(Some(vec!["cargo".into(), "test".into()])),
    decision: Ruling::Allow,
}];
let conversation = Conversation {
    instructions: Some("Answer concisely.".into()),
    stream: Stream::Both,
    permissions: Permissions::Restricted {
        rules,
        search: false,
        subagents: false,
    },
    ..Conversation::default()
};

// 1. Codex chat: queues multimodal prompts until the thread opens, auto-allows
// `cargo test`, asks on `rm -r build`, and emits unified actions.
let mut session = Session::new(Cli::Codex, Mode::Chat, &conversation, Path::new("/work"));
assert_eq!(session.arguments(), ["app-server"]);
assert!(String::from_utf8(session.opening()).unwrap().contains("thread/start"));
let msg = Message {
    content: vec![
        Content::Text("Inspect this.".into()),
        Content::image_bytes(b"PNG", "image/png"),
    ],
};
assert!(session.send(&msg).is_empty());
let opened = session.read(b"{\"id\":1,\"result\":{\"thread\":{\"id\":\"7f3a\"}}}\n");
assert_eq!(opened.events, [Event::Conversation("7f3a".into())]);
assert!(String::from_utf8(opened.reply).unwrap().contains("data:image/png;base64,UE5H"));

let allow_req = b"{\"id\":2,\"method\":\"item/commandExecution/requestApproval\",\"params\":{\"command\":\"/bin/bash -lc 'cargo test'\"}}\n";
assert_eq!(session.read(allow_req).reply, b"{\"id\":2,\"result\":{\"decision\":\"accept\"}}\n");

let ask_req = b"{\"id\":3,\"method\":\"item/commandExecution/requestApproval\",\"params\":{\"command\":\"/bin/bash -lc 'rm -r build'\"}}\n";
let Event::Permission { id, action, .. } = &session.read(ask_req).events[0] else {
    panic!("expected permission");
};
assert_eq!(*action, Action::Command("rm -r build".into()));
assert_eq!(session.answer(id, Decision::Deny), b"{\"id\":3,\"result\":{\"decision\":\"decline\"}}\n");

// 2. Claude one-shot: arbitrary chunk splits, streaming deltas, diffs, context, and turn end.
let mut claude = Session::new(Cli::ClaudeCode, Mode::OneShot, &conversation, Path::new("/work"));
let wire = concat!(
    r#"{"type":"system","subtype":"init","session_id":"0b0d","model":"haiku"}"#, "\n",
    r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Done."}}}"#, "\n",
    r#"{"type":"assistant","message":{"model":"haiku","content":[{"type":"tool_use","id":"e1","name":"Edit","input":{"file_path":"a.rs","old_string":"a","new_string":"b"}},{"type":"text","text":"Done."}]}}"#, "\n",
    r#"{"type":"result","subtype":"success","usage":{"input_tokens":12,"output_tokens":3,"iterations":[{"input_tokens":12}]},"modelUsage":{"haiku":{"contextWindow":200000}}}"#, "\n",
);
let (head, tail) = wire.as_bytes().split_at(110);
let mut events = claude.read(head).events;
events.extend(claude.read(tail).events);
assert!(events.contains(&Event::Context(Context { used: 12, size: 200_000 })));
assert_eq!(events.last(), Some(&Event::Ended(End::Done)));
assert!(claude.done_writing());

// 3. Sans-I/O model discovery and complete CLI runtime footprint (`Needs`).
let mut probe = Models::new(Cli::Antigravity);
probe.read(b"gemini-3.8-flash-low  Gemini 3.8 Flash (Low)\n");
assert_eq!(probe.outcome(true).unwrap()[0].id, "gemini-3.8-flash-low");
assert_eq!(Cli::Antigravity.needs().elsewhere, ["DBUS_SESSION_BUS_ADDRESS"]);
```

## Cargo Features & Platform Support

| Feature | Default | Dependencies Added | Platform Support | What It Enables |
|---|---|---|---|---|
| *(none)* | Yes | `serde_json` only | Any Rust target | `Session`, `Errand`, `Models`, `Permissions`, `Needs`, `Cli::screen`, session parsers |
| `run` | No | `rustix` | Linux 5.3+ (`pidfd`), macOS (`kqueue`) | `Run`, `Speaker`, `Running`, `Doing`, process-group guards, isolated homes, `Run::sessions`/`models`/`status` |
| `serde` | No | `serde` | Any Rust target | Symmetric `Serialize`/`Deserialize` on public config, event, request, session, and account types |
| `command` | No | `run` + `serde` + `x-tangent-lab-clic` | Linux 5.3+, macOS | The `agent` CLI binary (`run`, `terminal`, `status`, `models`, `sessions`, `account`, `sign-in`, `sign-out`) |

## Supported CLIs, Stability & Third-Party Terms

| CLI | Binary | Structured Interface | Ask-Everything Harness |
|---|---|---|---|
| Claude Code | `claude` | `claude --print` (`stream-json`) | `--settings={"permissions":{"ask":["*"]}}`, `--setting-sources=user`, `--permission-prompt-tool=stdio` |
| Codex | `codex` | `codex app-server` (JSON-RPC) | `approvalPolicy: "untrusted"`, `sandbox: "danger-full-access"`, MCP `default_tools_approval_mode: "prompt"` |
| Antigravity | `agy` | `agy acp` (ACP v1 JSON-RPC) | Isolated home `.gemini/antigravity-cli/settings.json` (`strict`) + `.gemini/config/hooks.json` |

- **Live contract checks:** Several upstream interfaces (`codex app-server`, Claude `--print /usage`, `agy usage --json`) are experimental or undocumented upstream. Run `cargo test -p x-tangent-lab-agent --features run --test contract -- --ignored` against installed CLIs before upgrading wrapped binaries.
- **Experimental `sign-in` errands:** `Operation::SignIn` / `agent sign-in` has unit coverage on recorded output but has not yet been verified end-to-end against all three live CLIs (notably whether `claude auth login` requires a PTY). Treat `sign-in` as experimental.
- **Credentials & third-party terms:** `agent` never reads, stores, or copies login tokens; credentials remain in each CLI's home folder. Claude Code, Codex, and Antigravity are third-party products of Anthropic, OpenAI, and Google; callers are responsible for using them in accordance with each vendor's terms and plan rules (for example, Google's Antigravity FAQ notes that wrapping `agy` inside third-party applications is not supported under consumer plans).

## Documentation & Contributing

- **Documentation index:** [`docs/README.md`](https://github.com/x-tangent-lab/agent/blob/main/docs/README.md)
- **User guide & recipes:** [`docs/guide.md`](https://github.com/x-tangent-lab/agent/blob/main/docs/guide.md)
- **Normative specification:** [`docs/spec.md`](https://github.com/x-tangent-lab/agent/blob/main/docs/spec.md)
- **CLI & JSONL reference:** [`docs/reference/cli-and-jsonl.md`](https://github.com/x-tangent-lab/agent/blob/main/docs/reference/cli-and-jsonl.md)
- **Architecture decisions:** [`docs/adr/`](https://github.com/x-tangent-lab/agent/tree/main/docs/adr)
- **Agent-readable docs:** [`llms.txt`](https://github.com/x-tangent-lab/agent/blob/main/llms.txt), [`llms-full.txt`](https://github.com/x-tangent-lab/agent/blob/main/llms-full.txt)
- **Changelog & security:** [`CHANGELOG.md`](https://github.com/x-tangent-lab/agent/blob/main/CHANGELOG.md), [`SECURITY.md`](https://github.com/x-tangent-lab/agent/blob/main/SECURITY.md)

`agent` is open source under `MIT OR Apache-2.0` and operates in **`issues-only`** mode (bug reports and scoped cross-CLI proposals welcome; external pull requests are closed). See [`CONTRIBUTING.md`](https://github.com/x-tangent-lab/agent/blob/main/CONTRIBUTING.md) and [`GOVERNANCE.md`](https://github.com/x-tangent-lab/agent/blob/main/GOVERNANCE.md).
