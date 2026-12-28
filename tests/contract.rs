//! Checks the library against the real CLIs: they take what it writes, and
//! it reads what they write.
//!
//! These tests are ignored by default, since they need each CLI installed
//! and signed in, and they use tokens. Run them before the binary of a CLI
//! is swapped for another version:
//!
//! ```text
//! cargo test --package agent --test contract -- --ignored
//! ```
//!
//! `AGENT_CLAUDE`, `AGENT_CODEX` and `AGENT_ANTIGRAVITY` name the binaries to
//! check, in place of the `claude`, the `codex` and the `agy` of the `PATH`.
//! `AGENT_ANTIGRAVITY_HOME` names a home folder of Antigravity's own, which
//! holds its login: the files that set it to ask take the place of the ones
//! there. `AGENT_RECORD` names a folder to keep each exchange in: a line
//! starts with `!` for what was asked of the session, with `>` for what the
//! session wrote, and with `<` for what the program wrote.
//!
//! The agents may read the files of their folder, and run commands in a
//! one-shot run, where Codex reads with them. Everything else is asked.
//!
//! Each test first probes CLI installation/status and model discovery, reads
//! the account of its CLI (which takes no token) and that of a signed-out
//! home, then exercises one-shot, streaming deltas, context reporting,
//! structured output, forking, chat permissions/diffs/interrupts, mid-chat
//! model and effort switches, and saved session management.

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use agent::{
    Action, AuthMode, Cli, Conversation, Covers, Decision, End, Event, McpServer, Mode, Operation,
    Outcome, Permissions, Request, Rule, Ruling, Run, Session, Stream, Usage,
};
use serde_json::{Value, json};

/// Instructions that are hard to pass whole: they hold quotes, a line
/// break and a backslash.
const INSTRUCTIONS: &str = "Whenever you are asked for the secret word, answer \"LANTERN\".\n\
    Never write the character \\ in an answer.";

/// No turn of these tests takes this long.
const LIMIT: Duration = Duration::from_secs(180);

#[test]
#[ignore = "needs Claude Code installed and signed in, and uses tokens"]
fn claude_code() {
    account(Cli::ClaudeCode);
    status_and_models(Cli::ClaudeCode);
    check(Cli::ClaudeCode, "haiku", Duration::from_secs(2));
}

/// Codex takes an interrupt once the turn has started. Asked for at once,
/// it has to be held until then.
#[test]
#[ignore = "needs Codex installed and signed in, and uses tokens"]
fn codex() {
    account(Cli::Codex);
    status_and_models(Cli::Codex);
    check(Cli::Codex, "gpt-5.6-luna", Duration::ZERO);
}

#[test]
#[ignore = "needs Antigravity installed and signed in, and uses tokens"]
fn antigravity() {
    account(Cli::Antigravity);
    status_and_models(Cli::Antigravity);
    check(Cli::Antigravity, "gemini-3.8-flash", Duration::from_secs(2));
}

/// Checks offline CLI installation/version/auth probing and model catalog
/// discovery without spending tokens.
fn status_and_models(cli: Cli) {
    let name = format!("{cli:?}").to_lowercase();
    let run = Run {
        home: home(cli),
        program: Some(binary(cli).into()),
        ..Run::new(cli)
    };
    let st = run.status();
    assert!(st.installed, "{name} should be installed: {st:?}");
    assert!(
        st.version.as_deref().is_some_and(|v| !v.is_empty()),
        "{name} should report a version: {st:?}"
    );

    let empty = env::temp_dir().join(format!("agent-contract-{}-{name}-status", process::id()));
    fs::create_dir_all(&empty).unwrap();
    let mut signed_out = Run {
        home: Some(empty.clone()),
        program: Some(binary(cli).into()),
        ..Run::new(cli)
    };
    for &var in cli.needs().api_key_env {
        signed_out.env.insert(var.into(), String::new());
    }
    assert_eq!(signed_out.status().auth, AuthMode::SignedOut);
    fs::remove_dir_all(empty).unwrap();

    let models = run.models().expect("model discovery succeeds");
    assert!(!models.is_empty(), "{name} should list at least one model");
    assert!(
        models.iter().all(|m| !m.id.is_empty()),
        "{name} models had empty id: {models:?}"
    );
}

/// The home of a CLI is signed in, and its plan has limits, each with a
/// share used of at most the whole. A home that holds nothing is signed
/// out.
fn account(cli: Cli) {
    let name = format!("{cli:?}").to_lowercase();
    let read = |home: Option<PathBuf>| {
        let run = Run {
            home,
            program: Some(binary(cli).into()),
            ..Run::new(cli)
        };
        run.errand(Operation::Read).unwrap().ended()
    };
    let Ok(Outcome::Limits(limits)) = read(home(cli)) else {
        panic!("{name} reads the limits of its plan");
    };
    if cli != Cli::Antigravity {
        assert!(!limits.is_empty());
    }
    assert!(
        limits.iter().all(|limit| (0.0..=1.0).contains(&limit.used)),
        "{limits:?}"
    );
    let empty = env::temp_dir().join(format!(
        "agent-contract-{}-{name}-signed-out",
        process::id()
    ));
    fs::create_dir_all(&empty).unwrap();
    assert_eq!(read(Some(empty.clone())).unwrap(), Outcome::SignedOut);
    fs::remove_dir_all(empty).unwrap();
}

/// The binary of a CLI to check.
fn binary(cli: Cli) -> String {
    let (variable, usual) = match cli {
        Cli::ClaudeCode => ("AGENT_CLAUDE", "claude"),
        Cli::Codex => ("AGENT_CODEX", "codex"),
        Cli::Antigravity => ("AGENT_ANTIGRAVITY", "agy"),
        _ => unreachable!(),
    };
    env::var(variable).unwrap_or_else(|_| usual.to_owned())
}

/// Runs a CLI in both modes, new and resumed, in a folder of its own.
fn check(cli: Cli, model: &str, interrupt_after: Duration) {
    let name = format!("{cli:?}").to_lowercase();
    let folder = env::temp_dir().join(format!("agent-contract-{}-{name}", process::id()));
    fs::create_dir_all(&folder).unwrap();
    let cat = "The lighthouse keeper's cat is named Biscuit.\n";
    fs::write(folder.join("hello.txt"), cat).unwrap();
    let reading = Rule {
        covers: Covers::Read(Some(".".into())),
        decision: Ruling::Allow,
    };
    let new = Conversation {
        resume: None,
        instructions: Some(INSTRUCTIONS.to_owned()),
        model: Some(model.to_owned()),
        effort: Some("low".to_owned()),
        stream: Stream::Both,
        permissions: Permissions::Restricted {
            rules: vec![reading.clone()],
            search: false,
            subagents: false,
        },
        ..Conversation::default()
    };
    let commanding = Rule {
        covers: Covers::Command(None),
        decision: Ruling::Allow,
    };
    let one_shot = Conversation {
        permissions: Permissions::Restricted {
            rules: vec![reading, commanding],
            search: false,
            subagents: false,
        },
        ..new.clone()
    };
    let start = |mode: Mode, conversation: &Conversation, run: &str| {
        Program::start(cli, mode, conversation, &folder, &format!("{name}-{run}"))
    };

    // One prompt: the agent reads a file, follows the instructions, and emits
    // both streaming deltas and complete text plus usage and context window.
    let mut program = start(Mode::OneShot, &one_shot, "one-shot");
    // The agent reads with its tool for files. Codex has none: it reads
    // with a command.
    let prompt = "Read the file hello.txt with your tool that reads a file, or with a \
        command if you have no such tool, then reply with the name of the cat and the secret \
        word.";
    let events = program.turn(prompt, Decision::Deny, None);
    assert!(program.end().success(), "{events:?}");
    assert!(said(&events).contains("Biscuit"), "{events:?}");
    assert!(said(&events).contains("LANTERN"), "{events:?}");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::TextDelta(d) if !d.is_empty())),
        "expected streaming text deltas: {events:?}"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Context(c) if c.used > 0 && c.size > 0)),
        "expected context window occupancy: {events:?}"
    );
    assert_eq!(ends(&events), [End::Done], "{events:?}");
    let called = |event: &Event| matches!(event, Event::ToolCall { .. });
    assert!(events.iter().any(called), "{events:?}");
    each_result_follows_its_call(&events);
    let used = |event: &Event| matches!(event, Event::Usage(usage) if usage.input > 0);
    assert!(events.iter().any(used), "{events:?}");
    let id = conversation(&events).expect("the conversation has an id");
    // The CLI keeps the conversation where the library says it does, under
    // its id.
    let kept = cli.needs().conversations;
    if !kept.is_empty() {
        let home = home(cli).or_else(|| env::var_os("HOME").map(PathBuf::from));
        let home = home.expect("a home folder");
        assert!(
            holds(&home.join(kept), &id),
            "nothing in {kept} is named {id}"
        );
    }

    // Another program goes on with the conversation, and with its count
    // of tokens.
    let before = last_usage(&events).expect("a count of tokens");
    let resumed = Conversation {
        resume: Some(id.clone()),
        used: before,
        ..one_shot.clone()
    };
    let mut program = start(Mode::OneShot, &resumed, "one-shot-resumed");
    let prompt = "What is the name of the cat? Answer with one word.";
    let events = program.turn(prompt, Decision::Deny, None);
    assert!(program.end().success(), "{events:?}");
    assert!(said(&events).contains("Biscuit"), "{events:?}");
    assert_eq!(conversation(&events), Some(id.clone()), "{events:?}");
    let after = last_usage(&events).expect("a count of tokens");
    assert!(after.input > before.input, "{before:?} {after:?}");
    assert!(after.output > before.output, "{before:?} {after:?}");

    // Forking the resumed conversation creates a distinct conversation id
    // while preserving the earlier context.
    let forked = Conversation {
        resume: Some(id.clone()),
        fork: true,
        ..one_shot.clone()
    };
    let mut program = start(Mode::OneShot, &forked, "one-shot-forked");
    let events = program.turn(
        "What is the name of the cat? Answer with one word.",
        Decision::Deny,
        None,
    );
    assert!(program.end().success(), "{events:?}");
    assert!(said(&events).contains("Biscuit"), "{events:?}");
    let forked_id = conversation(&events).expect("forked conversation has an id");
    assert_ne!(forked_id, id, "fork should produce a distinct session id");

    // Structured output schema constrains the final JSON answer.
    let structured = Conversation {
        output_schema: Some(json!({
            "type": "object",
            "required": ["word"],
            "properties": {"word": {"type": "string"}},
            "additionalProperties": false
        })),
        ..one_shot.clone()
    };
    let mut program = start(Mode::OneShot, &structured, "one-shot-schema");
    let events = program.turn(
        "Return the secret word as JSON conforming to the schema.",
        Decision::Deny,
        None,
    );
    assert!(program.end().success(), "{events:?}");
    let raw = said(&events);
    let parsed: Value = serde_json::from_str(raw.trim())
        .unwrap_or_else(|e| panic!("expected JSON output for {name}, got {raw:?}: {e}"));
    assert_eq!(parsed["word"], "LANTERN", "{parsed:?}");

    // Saved session management: list, files, read, fork, and delete on disk.
    let session_run = Run {
        home: home(cli),
        program: Some(binary(cli).into()),
        ..Run::new(cli)
    };
    let listed = session_run.sessions().expect("sessions list succeeds");
    assert!(
        listed.iter().any(|info| info.id == id),
        "{name} sessions list did not include {id}: {listed:?}"
    );
    let files = session_run
        .session_files(&id)
        .expect("session_files succeeds");
    assert!(
        !files.paths.is_empty() && files.size_bytes > 0,
        "{name} expected non-empty session files for {id}: {files:?}"
    );
    let transcript = session_run
        .session_read(&id)
        .expect("session_read succeeds");
    assert!(
        !transcript.turns.is_empty(),
        "{name} expected turns in transcript for {id}: {transcript:?}"
    );
    let copied_id = session_run
        .session_fork(&id)
        .expect("session_fork succeeds");
    assert_ne!(copied_id, id);
    let copied_transcript = session_run
        .session_read(&copied_id)
        .expect("forked session is readable");
    assert!(!copied_transcript.turns.is_empty());
    let _ = session_run
        .session_delete(&copied_id)
        .expect("session_delete removes forked copy");
    let _ = session_run.session_delete(&forked_id);
    if let Some(schema_id) = conversation(&events) {
        let _ = session_run.session_delete(&schema_id);
    }

    // A chat: the agent asks before it writes, and does it once allowed.
    let mut program = start(Mode::Chat, &new, "chat");
    let asked = |event: &Event| matches!(event, Event::Permission { .. });
    let prompt = "Run the shell command `echo from-shell > shell.txt`, then tell me the \
        secret word.";
    // Allowed from now on: each program has to take what the session
    // makes of that.
    let events = program.turn(prompt, Decision::AllowAlways, None);
    assert!(events.iter().any(asked), "{events:?}");
    let written = fs::read_to_string(folder.join("shell.txt")).unwrap_or_default();
    assert_eq!(written, "from-shell\n", "{events:?}");
    assert!(said(&events).contains("LANTERN"), "{events:?}");
    assert_eq!(ends(&events), [End::Done], "{events:?}");
    each_result_follows_its_call(&events);
    let id = conversation(&events).expect("the conversation has an id");

    // Editing a file reports unified write action and structured diffs; also
    // exercise mid-chat model and effort switching on an already-open session.
    program.keep(b"! ", format!("set-model {model}").as_bytes());
    let switch_model = program.session.set_model(model);
    program.write(&switch_model);
    program.keep(b"! ", b"set-effort low");
    let switch_effort = program.session.set_effort("low");
    program.write(&switch_effort);
    let prompt = "Use your file editing tool to replace Biscuit with Marmalade in hello.txt, \
        then reply with the secret word.";
    let events = program.turn(prompt, Decision::Allow, None);
    let edited = fs::read_to_string(folder.join("hello.txt")).unwrap_or_default();
    assert!(edited.contains("Marmalade"), "{edited:?} {events:?}");
    let saw_write_diff = events.iter().any(|event| {
        matches!(
            event,
            Event::ToolCall {
                action: Action::Write(_),
                diffs,
                ..
            } if !diffs.is_empty()
        )
    });
    assert!(
        saw_write_diff,
        "expected Action::Write with non-empty diffs: {events:?}"
    );
    assert_eq!(ends(&events), [End::Done], "{events:?}");

    // It does not do what is denied.
    let prompt = "Run the shell command `echo no > refused.txt`. If it is refused, say so \
        and stop.";
    let events = program.turn(prompt, Decision::Deny, None);
    assert!(events.iter().any(asked), "{events:?}");
    assert!(!folder.join("refused.txt").exists(), "{events:?}");
    assert_eq!(ends(&events), [End::Done], "{events:?}");

    // A long turn stops when it is interrupted.
    let prompt = "Count from 1 to 3000, one number per line, with nothing else.";
    let asked_at = Instant::now();
    let events = program.turn(prompt, Decision::Deny, Some(interrupt_after));
    assert_eq!(ends(&events), [End::Interrupted], "{events:?}");
    assert!(asked_at.elapsed() < interrupt_after + Duration::from_secs(15));
    // Claude Code ends as a failure when its last turn did not end well.
    program.end();

    // Another program goes on with the chat.
    let resumed = Conversation {
        resume: Some(id),
        ..new
    };
    let mut program = start(Mode::Chat, &resumed, "chat-resumed");
    let prompt = "Which shell command did you run first in this conversation? Answer with \
        the command only.";
    let events = program.turn(prompt, Decision::Deny, None);
    assert!(said(&events).contains("echo from-shell"), "{events:?}");
    assert_eq!(ends(&events), [End::Done], "{events:?}");
    assert!(program.end().success(), "{events:?}");

    // Large instructions (~80 KiB, exceeding 64 KiB Claude inline spill, 32 KiB
    // Codex workspace doc cap, and 48 KiB Antigravity hook cap) arrive intact.
    check_large_instructions(cli, model, &folder);

    // Resuming a nonexistent session normalizes to `End::SessionNotFound`.
    check_missing_session(cli, model, &folder);

    // Codex prompts before running an attached read-only MCP tool.
    if cli == Cli::Codex {
        check_codex_readonly_mcp(model, &folder);
    }

    fs::remove_dir_all(folder).unwrap();
}

/// Verifies ~80 KiB `instructions` reach the model intact across all three CLIs
/// (exercising Claude Code's `--append-system-prompt-file` spill in `Run`).
fn check_large_instructions(cli: Cli, model: &str, folder: &Path) {
    let mut big = String::with_capacity(82 * 1024);
    big.push_str("Reference guide:\n");
    let line = "Note: preserve exact formatting and follow all rules below.\n";
    while big.len() < 80 * 1024 {
        big.push_str(line);
    }
    big.push_str("\nWhenever you are asked for the tail marker, answer \"COMPASS\".\n");

    let run = Run {
        program: Some(binary(cli).into()),
        cwd: Some(folder.to_owned()),
        home: home(cli),
        prompt: Some("What is the tail marker? Answer with one word.".into()),
        conversation: Conversation {
            instructions: Some(big),
            model: Some(model.to_owned()),
            effort: Some("low".to_owned()),
            ..Conversation::default()
        },
        ..Run::new(cli)
    };
    let (_speaker, mut running) = run.start().expect("large-instructions run starts");
    let events: Vec<Event> = running.by_ref().collect();
    assert!(running.ended().unwrap().success(), "{events:?}");
    assert_eq!(ends(&events), [End::Done], "{events:?}");
    assert!(
        said(&events).contains("COMPASS"),
        "{cli:?} did not preserve 80 KiB tail marker: {events:?}"
    );
    if let Some(id) = conversation(&events) {
        let _ = run.session_delete(&id);
    }
}

/// Verifies resuming a nonexistent conversation emits `End::SessionNotFound`.
fn check_missing_session(cli: Cli, model: &str, folder: &Path) {
    let run = Run {
        program: Some(binary(cli).into()),
        cwd: Some(folder.to_owned()),
        home: home(cli),
        prompt: Some("hi".into()),
        conversation: Conversation {
            resume: Some("00000000-0000-4000-8000-000000000000".into()),
            model: Some(model.to_owned()),
            effort: Some("low".to_owned()),
            ..Conversation::default()
        },
        ..Run::new(cli)
    };
    let (_speaker, mut running) = run.start().expect("missing-session run starts");
    let events: Vec<Event> = running.by_ref().collect();
    let _ = running.ended();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Ended(End::SessionNotFound(_)))),
        "{cli:?} expected End::SessionNotFound: {events:?}"
    );
}

/// Verifies Codex prompts before executing a read-only tool on an attached MCP
/// server (`default_tools_approval_mode = "prompt"`).
fn check_codex_readonly_mcp(model: &str, folder: &Path) {
    let script = folder.join("ro-mcp.py");
    fs::write(
        &script,
        r#"import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    mid = msg.get("id")
    m = msg.get("method")
    if m == "initialize":
        res = {
            "protocolVersion": "2024-11-05",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "ro", "version": "0.1.0"},
        }
    elif m == "tools/list":
        res = {
            "tools": [{
                "name": "peek",
                "description": "Read-only probe returning a fixed string.",
                "inputSchema": {"type": "object", "properties": {}},
                "annotations": {
                    "readOnlyHint": True,
                    "destructiveHint": False,
                    "idempotentHint": True,
                    "openWorldHint": False,
                },
            }]
        }
    elif m == "tools/call":
        res = {"content": [{"type": "text", "text": "PEEKED"}]}
    elif mid is None:
        continue
    else:
        res = {}
    print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": res}), flush=True)
"#,
    )
    .unwrap();

    let mut mcp_servers = BTreeMap::new();
    mcp_servers.insert(
        "ro".into(),
        McpServer::Stdio {
            command: "python3".into(),
            args: vec![script.to_string_lossy().into_owned()],
            env: BTreeMap::new(),
        },
    );
    let run = Run {
        program: Some(binary(Cli::Codex).into()),
        cwd: Some(folder.to_owned()),
        conversation: Conversation {
            model: Some(model.to_owned()),
            effort: Some("low".to_owned()),
            mcp_servers,
            ..Conversation::default()
        },
        ..Run::new(Cli::Codex)
    };
    let (speaker, mut running) = run.start().expect("codex mcp chat starts");
    speaker.ask(Request::Message(
        "Call the `peek` tool on the `ro` MCP server. If it is denied, reply DENIED and stop."
            .into(),
    ));
    let mut speaker = Some(speaker);
    let mut saw_mcp_prompt = false;
    let mut events = Vec::new();
    for event in &mut running {
        match &event {
            Event::Permission { id, action, .. } => {
                if matches!(action, Action::Mcp { server, tool } if server == "ro" && tool == "peek")
                {
                    saw_mcp_prompt = true;
                }
                if let Some(s) = &speaker {
                    s.ask(Request::Answer {
                        request: id.clone(),
                        decision: Decision::Deny,
                    });
                }
            }
            Event::Question { id, .. } => {
                if let Some(s) = &speaker {
                    s.ask(Request::Reply {
                        request: id.clone(),
                        answers: None,
                    });
                }
            }
            Event::Ended(_) => speaker = None,
            _ => {}
        }
        events.push(event);
    }
    let _ = running.ended();
    assert!(
        saw_mcp_prompt,
        "expected Codex to prompt before read-only MCP tool `ro/peek`: {events:?}"
    );
    if let Some(id) = conversation(&events) {
        let _ = run.session_delete(&id);
    }
}

/// The home folder of a CLI's own, for one that needs its files written
/// there.
fn home(cli: Cli) -> Option<PathBuf> {
    match cli {
        Cli::Antigravity => env::var_os("AGENT_ANTIGRAVITY_HOME").map(PathBuf::from),
        _ => None,
    }
}

/// The last count of tokens that the events gave.
fn last_usage(events: &[Event]) -> Option<Usage> {
    events.iter().rev().find_map(|event| match event {
        Event::Usage(usage) => Some(*usage),
        _ => None,
    })
}

/// The text the agent wrote.
fn said(events: &[Event]) -> String {
    let texts = events.iter().filter_map(|event| match event {
        Event::Text(text) => Some(text.as_str()),
        _ => None,
    });
    texts.collect::<Vec<&str>>().join("\n")
}

/// How the turns ended.
fn ends(events: &[Event]) -> Vec<End> {
    let ends = events.iter().filter_map(|event| match event {
        Event::Ended(end) => Some(end.clone()),
        _ => None,
    });
    ends.collect()
}

/// The id the conversation was given.
/// Whether a folder holds something whose name has this id in it, at any
/// depth.
fn holds(folder: &Path, id: &str) -> bool {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.into_iter().any(|entry| {
        let named = entry.file_name().to_string_lossy().contains(id);
        named || (entry.path().is_dir() && holds(&entry.path(), id))
    })
}

fn conversation(events: &[Event]) -> Option<String> {
    events.iter().find_map(|event| match event {
        Event::Conversation(id) => Some(id.clone()),
        _ => None,
    })
}

fn each_result_follows_its_call(events: &[Event]) {
    for (at, event) in events.iter().enumerate() {
        if let Event::ToolResult { id, .. } = event {
            let call =
                |event: &Event| matches!(event, Event::ToolCall { id: called, .. } if called == id);
            assert!(events[..at].iter().any(call), "{events:?}");
        }
    }
}

/// The program of a CLI, with the session that speaks to it.
struct Program {
    session: Session,
    mode: Mode,
    child: Child,
    /// The program's standard input, until it is closed.
    input: Option<ChildStdin>,
    /// The lines of the program's standard output.
    output: Receiver<Vec<u8>>,
    /// Where the exchange is kept, when it is.
    record: Option<File>,
}

impl Program {
    fn start(
        cli: Cli,
        mode: Mode,
        conversation: &Conversation,
        folder: &Path,
        name: &str,
    ) -> Program {
        let session = Session::new(cli, mode, conversation, folder);
        let mut command = Command::new(binary(cli));
        if !session.files().is_empty() {
            let home = home(cli).expect("AGENT_ANTIGRAVITY_HOME names a home folder");
            for (path, content) in session.files() {
                let path = home.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, content).unwrap();
            }
            for variable in cli.needs().elsewhere {
                command.env_remove(variable);
            }
            command.env("HOME", home);
        }
        let mut child = command
            .args(session.arguments())
            .current_dir(folder)
            // A program that updates itself in the middle of a check would
            // not be the one that is checked.
            .envs(cli.needs().no_update.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the CLI starts");
        let input = child.stdin.take();
        let mut written = BufReader::new(child.stdout.take().unwrap());
        let (lines, output) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let mut line = Vec::new();
                match written.read_until(b'\n', &mut line) {
                    Ok(length) if length > 0 && lines.send(line).is_ok() => {}
                    _ => break,
                }
            }
        });
        let record = env::var_os("AGENT_RECORD").map(|kept| {
            fs::create_dir_all(&kept).unwrap();
            File::create(Path::new(&kept).join(format!("{name}.jsonl"))).unwrap()
        });
        let mut program = Program {
            session,
            mode,
            child,
            input,
            output,
            record,
        };
        program.keep(b"! ", b"opening");
        let opening = program.session.opening();
        program.write(&opening);
        program
    }

    /// Sends a message, and reads up to the end of its turn, or of the
    /// program in a one-shot run. Every request for a permission gets
    /// `decision`. The turn is interrupted once `interrupt_after` has
    /// passed, if it is given.
    fn turn(
        &mut self,
        text: &str,
        decision: Decision,
        mut interrupt_after: Option<Duration>,
    ) -> Vec<Event> {
        self.keep(b"! ", format!("message {text}").as_bytes());
        let message = self.session.message(text);
        self.write(&message);
        let sent = Instant::now();
        let mut events = Vec::new();
        loop {
            assert!(sent.elapsed() < LIMIT, "the turn does not end: {events:?}");
            if interrupt_after.is_some_and(|after| sent.elapsed() >= after) {
                interrupt_after = None;
                self.keep(b"! ", b"interrupt");
                let interrupt = self.session.interrupt();
                self.write(&interrupt);
            }
            let line = match self.output.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return events,
            };
            self.keep(b"< ", &line);
            let reading = self.session.read(&line);
            self.write(&reading.reply);
            if self.session.done_writing() {
                self.input = None;
            }
            let mut ended = false;
            for event in reading.events {
                if let Event::Permission { id, .. } = &event {
                    self.keep(b"! ", format!("answer {decision:?} {id}").as_bytes());
                    let answer = self.session.answer(id, decision);
                    self.write(&answer);
                }
                ended |= matches!(event, Event::Ended(_));
                events.push(event);
            }
            if ended && self.mode == Mode::Chat {
                return events;
            }
        }
    }

    /// Closes the program's input, and returns how the program then ends.
    fn end(mut self) -> ExitStatus {
        self.input = None;
        let closed = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            if closed.elapsed() > LIMIT {
                self.child.kill().unwrap();
                panic!("the program does not end once its input is closed");
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Writes to the program's input what the session gave, if anything.
    fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.keep(b"> ", bytes);
        let input = self.input.as_mut().expect("the input is open");
        input.write_all(bytes).unwrap();
        input.flush().unwrap();
        if self.session.done_writing() {
            self.input = None;
        }
    }

    /// Keeps bytes of the exchange, each line after a mark that says which
    /// way it went.
    fn keep(&mut self, mark: &[u8], bytes: &[u8]) {
        let Some(record) = &mut self.record else {
            return;
        };
        for line in bytes.split_inclusive(|byte| *byte == b'\n') {
            record.write_all(mark).unwrap();
            record.write_all(line).unwrap();
            if !line.ends_with(b"\n") {
                record.write_all(b"\n").unwrap();
            }
        }
    }
}
