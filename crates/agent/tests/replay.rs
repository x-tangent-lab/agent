//! Replays the exchanges in `recorded`, which the contract check made with
//! the real CLIs, at no cost.
//!
//! A line of a recording starts with `!` for what was asked of the session,
//! with `>` for what the session then wrote, and with `<` for what the
//! program wrote. What is long or personal was cut from the program's lines.

use std::fs;
use std::path::Path;

use agent::{
    Cli, Conversation, Covers, Decision, End, Event, Mode, Permissions, Rule, Ruling, Session,
    Stream,
};

/// The folder that the recordings name, in place of the one of each check.
const FOLDER: &str = "/work";

/// What the conversations of the recordings were opened with: the agent may
/// read the files of its folder, and run commands in a one-shot run.
fn conversation(resume: Option<&str>, model: &str, mode: Mode) -> Conversation {
    let mut rules = vec![Rule {
        covers: Covers::Read(Some(".".into())),
        decision: Ruling::Allow,
    }];
    if mode == Mode::OneShot {
        rules.push(Rule {
            covers: Covers::Command(None),
            decision: Ruling::Allow,
        });
    }
    Conversation {
        resume: resume.map(str::to_owned),
        instructions: Some(
            "Whenever you are asked for the secret word, answer \"LANTERN\".\n\
             Never write the character \\ in an answer."
                .to_owned(),
        ),
        model: Some(model.to_owned()),
        effort: Some("low".to_owned()),
        permissions: Permissions::Restricted {
            rules,
            search: false,
            subagents: true,
        },
        ..Conversation::default()
    }
}

/// The lines of a recording.
fn recorded(name: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/recorded/{name}.jsonl"));
    let lines = fs::read_to_string(path).unwrap();
    lines.lines().map(str::to_owned).collect()
}

/// What a replay gave: the events, and each line the session wrote.
struct Replayed {
    events: Vec<Event>,
    written: Vec<String>,
}

/// Asks of a new session what the recording asked, and gives it the
/// program's lines cut into pieces of `piece` bytes. `interrupt_at` asks for
/// an interrupt before that line of the recording, in place of the recorded
/// ones.
fn replay(
    lines: &[String],
    cli: Cli,
    mode: Mode,
    conversation: &Conversation,
    piece: usize,
    interrupt_at: Option<usize>,
) -> Replayed {
    let mut session = Session::new(cli, mode, conversation, Path::new(FOLDER));
    let mut replayed = Replayed {
        events: Vec::new(),
        written: Vec::new(),
    };
    // The program's lines that the session has not read yet.
    let mut unread = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let (mark, rest) = line.split_at(2);
        if mark != "< " {
            replayed.read(&mut session, &mut unread, piece);
        }
        if interrupt_at == Some(at) {
            replayed.written.extend(text_lines(&session.interrupt()));
        }
        let asked: Vec<&str> = rest.splitn(3, ' ').collect();
        let wrote = match (mark, asked.as_slice()) {
            ("< ", _) => {
                unread.extend_from_slice(rest.as_bytes());
                unread.push(b'\n');
                continue;
            }
            // What the session wrote is compared once the replay is over.
            ("> ", _) => continue,
            ("! ", ["opening"]) => session.opening(),
            ("! ", ["message", ..]) => session.message(rest.split_once(' ').unwrap().1),
            ("! ", ["answer", "Allow", id]) => session.answer(id, Decision::Allow),
            ("! ", ["answer", "AllowAlways", id]) => session.answer(id, Decision::AllowAlways),
            ("! ", ["answer", "Deny", id]) => session.answer(id, Decision::Deny),
            ("! ", ["interrupt"]) if interrupt_at.is_some() => Vec::new(),
            ("! ", ["interrupt"]) => session.interrupt(),
            _ => panic!("line {at} of the recording is not understood: {line}"),
        };
        replayed.written.extend(text_lines(&wrote));
    }
    replayed.read(&mut session, &mut unread, piece);
    replayed
}

impl Replayed {
    /// Gives the session what it has not read, in pieces of `piece` bytes.
    fn read(&mut self, session: &mut Session, unread: &mut Vec<u8>, piece: usize) {
        for piece in unread.chunks(piece) {
            let reading = session.read(piece);
            self.events.extend(reading.events);
            self.written.extend(text_lines(&reading.reply));
        }
        unread.clear();
    }
}

fn text_lines(bytes: &[u8]) -> Vec<String> {
    let text = str::from_utf8(bytes).unwrap();
    text.lines().map(str::to_owned).collect()
}

/// A word for each event that has a meaning, in order.
fn kinds(events: &[Event]) -> String {
    let kinds = events.iter().filter_map(|event| match event {
        Event::Conversation(_) => Some("Conversation"),
        Event::Text(_) => Some("Text"),
        Event::Thinking(_) => Some("Thinking"),
        Event::ToolCall { .. } => Some("ToolCall"),
        Event::ToolResult { .. } => Some("ToolResult"),
        Event::Permission { .. } => Some("Permission"),
        Event::Usage(_) => Some("Usage"),
        Event::Context(_) => Some("Context"),
        Event::Plan(_) => Some("Plan"),
        Event::Ended(End::Done) => Some("Done"),
        Event::Ended(End::Interrupted) => Some("Interrupted"),
        Event::Ended(End::Failed(_)) => Some("Failed"),
        Event::Other(_) | _ => None,
    });
    kinds.collect::<Vec<&str>>().join(" ")
}

/// The recordings: the CLI, its model, the mode, the name of the recording
/// of a new conversation, and the events of that one and of its resumption.
const RECORDINGS: [(Cli, &str, Mode, &str, [&str; 2]); 6] = [
    (
        Cli::ClaudeCode,
        "haiku",
        Mode::OneShot,
        "claude-one-shot",
        [
            "Conversation ToolCall ToolResult Text Usage Context Done",
            "Conversation Text Usage Context Done",
        ],
    ),
    (
        Cli::ClaudeCode,
        "haiku",
        Mode::Chat,
        "claude-chat",
        [
            "Conversation ToolCall Permission ToolResult Text Usage Context Done \
             ToolCall Permission ToolResult Text Usage Context Done \
             Text Usage Interrupted",
            "Conversation Text Usage Context Done",
        ],
    ),
    (
        Cli::Antigravity,
        "gemini-3.8-flash",
        Mode::OneShot,
        "antigravity-one-shot",
        [
            "Conversation Context Context ToolCall ToolResult Text Context Usage Done",
            "Conversation Text Context Usage Done",
        ],
    ),
    (
        Cli::Antigravity,
        "gemini-3.8-flash",
        Mode::Chat,
        "antigravity-chat",
        [
            "Conversation Context Context ToolCall Permission ToolResult Text Context Usage Done \
             Context ToolCall Permission ToolResult Usage Done Text Context Usage Interrupted",
            "Conversation Text Context Usage Done",
        ],
    ),
    (
        Cli::Codex,
        "gpt-5.6-luna",
        Mode::OneShot,
        "codex-one-shot",
        [
            "Conversation Text ToolCall ToolResult Usage Context Text Usage Context Done",
            "Conversation Usage Context Text Usage Context Done",
        ],
    ),
    (
        Cli::Codex,
        "gpt-5.6-luna",
        Mode::Chat,
        "codex-chat",
        [
            "Conversation Text ToolCall Permission ToolResult Usage Context Text Usage Context \
             Done Text ToolCall Permission ToolResult Usage Context Text Usage Context Done \
             Interrupted",
            // Codex tells the count of the conversation again when it resumes.
            "Conversation Usage Context Text Usage Context Done",
        ],
    ),
];

/// With the real programs' lines, a session writes what those programs
/// took, reads the events they meant, and does both the same wherever the
/// lines are cut.
#[test]
fn a_recorded_exchange_replays_as_it_went() {
    for (cli, model, mode, name, events) in RECORDINGS {
        let mut id = None;
        for (name, events) in [name.to_owned(), format!("{name}-resumed")]
            .iter()
            .zip(events)
        {
            let lines = recorded(name);
            let conversation = conversation(id.as_deref(), model, mode);
            let whole = replay(&lines, cli, mode, &conversation, usize::MAX, None);

            let expected: Vec<&str> = lines
                .iter()
                .filter_map(|line| line.strip_prefix("> "))
                .collect();
            assert_eq!(whole.written, expected, "{name}");
            assert_eq!(kinds(&whole.events), events, "{name}");
            // Every recorded exchange reports non-zero context window size with used <= size.
            let contexts: Vec<_> = whole
                .events
                .iter()
                .filter_map(|e| match e {
                    Event::Context(ctx) => Some(*ctx),
                    _ => None,
                })
                .collect();
            assert!(!contexts.is_empty(), "{name}: expected context events");
            for ctx in contexts {
                assert!(ctx.size > 0 && ctx.used <= ctx.size, "{name}: {ctx:?}");
            }
            for (at, event) in whole.events.iter().enumerate() {
                if let Event::ToolResult { id, .. } = event {
                    let call = |event: &Event| matches!(event, Event::ToolCall { id: called, .. } if called == id);
                    assert!(whole.events[..at].iter().any(call), "{name}: {id}");
                }
                if let Event::Permission { action, .. } = event {
                    let matched = whole.events[..at].iter().rev().find_map(|prev| match prev {
                        Event::ToolCall { action, .. } => Some(action),
                        _ => None,
                    });
                    assert_eq!(
                        matched,
                        Some(action),
                        "{name}: ToolCall action matches Permission"
                    );
                }
            }
            for piece in [1, 2, 3, 7, 64, 1000] {
                let cut = replay(&lines, cli, mode, &conversation, piece, None);
                assert_eq!(cut.events, whole.events, "{name}, pieces of {piece}");
                assert_eq!(cut.written, whole.written, "{name}, pieces of {piece}");
            }
            // Recordings from streaming CLIs yield the exact same text when
            // streamed as deltas vs complete blocks.
            if matches!(cli, Cli::Codex | Cli::Antigravity) {
                let both_conv = Conversation {
                    stream: Stream::Both,
                    ..conversation.clone()
                };
                let deltas_conv = Conversation {
                    stream: Stream::Deltas,
                    ..conversation.clone()
                };
                let both = replay(&lines, cli, mode, &both_conv, usize::MAX, None);
                let deltas = replay(&lines, cli, mode, &deltas_conv, usize::MAX, None);
                let joined_deltas: String = both
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        Event::TextDelta(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                let joined_blocks: String = both
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        Event::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                assert!(!joined_deltas.is_empty(), "{name}: expected text deltas");
                assert_eq!(joined_deltas, joined_blocks, "{name}: deltas match blocks");
                assert!(
                    deltas
                        .events
                        .iter()
                        .all(|e| !matches!(e, Event::Text(_) | Event::Thinking(_))),
                    "{name}: deltas-only mode emits no complete text/thinking blocks"
                );
                let only_deltas: String = deltas
                    .events
                    .iter()
                    .filter_map(|e| match e {
                        Event::TextDelta(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                assert_eq!(only_deltas, joined_deltas, "{name}");
            }

            // The resumption goes on with the conversation of this one.
            id = whole.events.iter().find_map(|event| match event {
                Event::Conversation(id) => Some(id.clone()),
                _ => None,
            });
        }
    }
}

/// Codex interrupts a turn by an id that comes after the turn was asked
/// for. Wherever in a chat the caller interrupts, Codex is asked once to
/// stop the turn that runs or the one that comes, and is asked nothing when
/// there is none.
#[test]
fn an_interrupt_at_any_point_of_a_codex_chat_stops_the_turn_of_that_point() {
    let lines = recorded("codex-chat");
    let conversation = conversation(None, "gpt-5.6-luna", Mode::Chat);
    // The turn that runs before each line, and how many are on their way.
    let (mut running, mut coming) = (None::<String>, 0u32);
    for at in 0..lines.len() {
        // The turn that is the next to start.
        let next = lines[at..].iter().find_map(|line| started(line));
        let expected: Vec<String> = match (&running, coming) {
            (Some(turn), _) => vec![turn.clone()],
            (None, 1..) => vec![next.expect("a turn that was asked for starts")],
            (None, 0) => vec![],
        };

        let replayed = replay(
            &lines,
            Cli::Codex,
            Mode::Chat,
            &conversation,
            usize::MAX,
            Some(at),
        );
        let interrupted: Vec<String> = replayed
            .written
            .iter()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|message| message["method"] == "turn/interrupt")
            .map(|message| message["params"]["turnId"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(interrupted, expected, "interrupted before line {at}");

        let line = &lines[at];
        if line.starts_with("! message") {
            coming += 1;
        } else if let Some(turn) = started(line) {
            (running, coming) = (Some(turn), coming - 1);
        } else if line.starts_with("< ") && line.contains(r#""method":"turn/completed""#) {
            running = None;
        }
    }
}

/// The id of the turn that a line of Codex says has started.
fn started(line: &str) -> Option<String> {
    let message: serde_json::Value = serde_json::from_str(line.strip_prefix("< ")?).ok()?;
    let turn = message["params"]["turn"]["id"].as_str()?;
    (message["method"] == "turn/started").then(|| turn.to_owned())
}
