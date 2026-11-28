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
//! Each test first reads the account of its CLI, which takes no token, and
//! that of a home folder that is signed out.

use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use agent::{
    Cli, Conversation, Covers, Decision, End, Event, Mode, Operation, Outcome, Permissions, Rule,
    Ruling, Run, Session, Usage,
};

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
    check(Cli::ClaudeCode, "haiku", Duration::from_secs(2));
}

/// Codex takes an interrupt once the turn has started. Asked for at once,
/// it has to be held until then.
#[test]
#[ignore = "needs Codex installed and signed in, and uses tokens"]
fn codex() {
    account(Cli::Codex);
    check(Cli::Codex, "gpt-5.6-luna", Duration::ZERO);
}

#[test]
#[ignore = "needs Antigravity installed and signed in, and uses tokens"]
fn antigravity() {
    account(Cli::Antigravity);
    check(Cli::Antigravity, "gemini-3.8-flash", Duration::from_secs(2));
}

/// An agent that the library knows by its protocol alone. Antigravity's
/// program stands for one here: it is started on the protocol by an
/// argument of the caller, and spoken to with nothing of its own.
#[test]
#[ignore = "needs Antigravity installed and signed in, and uses tokens"]
fn acp() {
    check(Cli::Acp, "gemini-3.8-flash", Duration::from_secs(2));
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
        run.errand(Operation::Read).unwrap().ended().unwrap()
    };
    let Ok(Outcome::Limits(limits)) = read(home(cli)) else {
        panic!("{name} reads the limits of its plan");
    };
    assert!(!limits.is_empty());
    assert!(
        limits.iter().all(|limit| (0.0..=1.0).contains(&limit.used)),
        "{limits:?}"
    );
    let empty = env::temp_dir().join(format!(
        "agent-contract-{}-{name}-signed-out",
        process::id()
    ));
    fs::create_dir_all(&empty).unwrap();
    assert_eq!(read(Some(empty.clone())), Ok(Outcome::SignedOut));
    fs::remove_dir_all(empty).unwrap();
}

/// The binary of a CLI to check.
fn binary(cli: Cli) -> String {
    let (variable, usual) = match cli {
        Cli::ClaudeCode => ("AGENT_CLAUDE", "claude"),
        Cli::Codex => ("AGENT_CODEX", "codex"),
        Cli::Antigravity | Cli::Acp => ("AGENT_ANTIGRAVITY", "agy"),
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
        permissions: Permissions::Restricted {
            rules: vec![reading.clone()],
            search: false,
        },
        used: Usage::default(),
    };
    let commanding = Rule {
        covers: Covers::Command(None),
        decision: Ruling::Allow,
    };
    let one_shot = Conversation {
        permissions: Permissions::Restricted {
            rules: vec![reading, commanding],
            search: false,
        },
        ..new.clone()
    };
    let start = |mode: Mode, conversation: &Conversation, run: &str| {
        Program::start(cli, mode, conversation, &folder, &format!("{name}-{run}"))
    };

    // One prompt: the agent reads a file and follows the instructions.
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
    assert_eq!(conversation(&events), Some(id), "{events:?}");
    let after = last_usage(&events).expect("a count of tokens");
    assert!(after.input > before.input, "{before:?} {after:?}");
    assert!(after.output > before.output, "{before:?} {after:?}");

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
    assert!(program.end().success(), "{events:?}");

    fs::remove_dir_all(folder).unwrap();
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
        // What makes the program speak the protocol, when the library does
        // not say it.
        let more: &[&str] = match cli {
            Cli::Acp => &["acp"],
            _ => &[],
        };
        let mut command = Command::new(binary(cli));
        if !session.files().is_empty() {
            let home = home(cli).expect("AGENT_ANTIGRAVITY_HOME names a home folder");
            for (path, content) in session.files() {
                let path = home.join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, content).unwrap();
            }
            command.env("HOME", home);
        }
        let mut child = command
            .args(session.arguments())
            .args(more)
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
