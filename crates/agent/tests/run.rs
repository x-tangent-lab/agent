//! Runs of a stand-in for the program of Claude Code: what carrying a run
//! has to get right, whatever the program does. No test here needs a login
//! or uses a token.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};
use std::{env, fs};

use agent::{Action, Cli, Conversation, Decision, End, Event, Operation, Outcome, Request, Run};

mod ticks;

/// A run of the stand-in, which does what these instructions name: a chat
/// when it has no prompt.
fn run(prompt: Option<&str>, instructions: &str) -> Run {
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stand-in/claude");
    Run {
        prompt: prompt.map(Into::into),
        conversation: Conversation {
            instructions: Some(instructions.into()),
            ..Conversation::default()
        },
        program: Some(program),
        ..Run::new(Cli::ClaudeCode)
    }
}

/// The texts of the agent, in the order they came.
fn texts(events: &[Event]) -> Vec<&str> {
    let events = events.iter();
    let texts = events.filter_map(|event| match event {
        Event::Text(text) => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// How many turns ended this way.
fn ended(events: &[Event], end: &End) -> usize {
    let ends = events.iter();
    ends.filter(|event| matches!(event, Event::Ended(ended) if ended == end))
        .count()
}

/// The twenty thousand texts that the stand-in writes before it reads
/// anything, when its instructions are to flood.
fn flood() -> Vec<String> {
    (1..=20000).map(|number| number.to_string()).collect()
}

/// Neither side waits for the other. A prompt and an output that are both
/// larger than a pipe pass whole, in order, when the program writes all it
/// has before it reads anything, and a program that never reads its prompt
/// ends its turn all the same.
#[test]
fn a_program_that_floods_or_never_reads_holds_nothing_up() {
    let prompt = "p".repeat(1 << 20);
    let (_speaker, mut running) = run(Some(&prompt), "flood").start().unwrap();
    let events: Vec<Event> = running.by_ref().collect();
    let mut expected = flood();
    expected.push(format!("heard {prompt} of {}", prompt.len()));
    assert_eq!(texts(&events), expected);
    assert_eq!(ended(&events, &End::Done), 1);
    assert_eq!(running.ended().unwrap().code(), Some(0));

    // This one is gone while much of what it wrote is still to be read.
    let (_speaker, mut running) = run(Some(&prompt), "deaf").start().unwrap();
    let events: Vec<Event> = running.by_ref().collect();
    let mut expected = flood();
    expected.push("not reading".into());
    assert_eq!(texts(&events), expected);
    assert_eq!(ended(&events, &End::Done), 1);
    assert_eq!(running.ended().unwrap().code(), Some(0));
}

/// All that a chat is asked reaches the program, in the order it was asked,
/// however much that is and whatever the program does meanwhile: here it
/// is asked more than a pipe holds while the program writes and reads
/// nothing. What the session answers by itself reaches the program too.
/// The chat ends when the caller lets go of it, once the program has taken
/// everything, and the program then ends by itself.
#[test]
fn what_a_chat_is_asked_reaches_the_program_in_order_until_the_caller_lets_go() {
    let (speaker, mut running) = run(None, "flood").start().unwrap();
    let long = "x".repeat(10_000);
    for number in 0..300 {
        speaker.ask(Request::Message(format!("m{number} {long}")));
    }
    speaker.ask(Request::Message("ask".into()));

    let mut speaker = Some(speaker);
    let mut events = Vec::new();
    for event in &mut running {
        match (&event, &speaker) {
            // The answer goes to the request that waits.
            (
                Event::Permission {
                    id,
                    action,
                    tool,
                    input,
                },
                Some(asking),
            ) => {
                assert_eq!((id.as_str(), tool.as_str()), ("p1", "Bash"));
                assert_eq!(*action, Action::Command("rm -r build".into()));
                assert_eq!(input["command"], "rm -r build");
                asking.ask(Request::Answer {
                    request: id.clone(),
                    decision: Decision::Deny,
                });
            }
            // Once that turn is over, the program asks for what the session
            // refuses by itself.
            (Event::Ended(_), Some(asking)) if texts(&events).last() == Some(&"deny") => {
                asking.ask(Request::Message("probe".into()));
            }
            // Then a turn is started and stopped, the last message is asked
            // and the chat is let go of at once.
            (Event::Ended(_), Some(asking)) if texts(&events).last() == Some(&"error") => {
                asking.ask(Request::Message("wait".into()));
                asking.ask(Request::Interrupt);
                asking.ask(Request::Message(format!("last {long}")));
                speaker = None;
            }
            _ => {}
        }
        events.push(event);
    }

    let mut expected = flood();
    let heard = |name: String| format!("heard {name} of {}", name.len() + 1 + long.len());
    expected.extend((0..300).map(|number| heard(format!("m{number}"))));
    expected.extend(["deny".to_owned(), "error".to_owned(), heard("last".into())]);
    assert_eq!(texts(&events), expected);
    assert_eq!(ended(&events, &End::Done), 303);
    assert_eq!(ended(&events, &End::Interrupted), 1);
    assert_eq!(running.ended().unwrap().code(), Some(0));
}

/// Letting go of a chat cuts nothing short, whatever its program does when
/// its input ends: the turns that were asked for run to their end first,
/// also for a program that would be gone at once. What the agent asks for
/// meanwhile is denied, since nobody is left to answer: a request that
/// comes after the caller has let go, and one that was waiting then.
#[test]
fn letting_go_of_a_chat_lets_its_turns_end_and_denies_what_is_asked() {
    let (speaker, mut running) = run(None, "abrupt").start().unwrap();
    speaker.ask(Request::Message("one".into()));
    speaker.ask(Request::Message("ask".into()));
    drop(speaker);
    let events: Vec<Event> = running.by_ref().collect();
    assert!(!events.iter().any(|e| matches!(e, Event::Permission { .. })));
    assert_eq!(texts(&events), ["heard one of 3", "deny"]);
    assert_eq!(ended(&events, &End::Done), 2);
    assert_eq!(running.ended().unwrap().code(), Some(0));

    let (speaker, mut running) = run(None, "abrupt").start().unwrap();
    speaker.ask(Request::Message("ask".into()));
    let mut speaker = Some(speaker);
    let mut events = Vec::new();
    for event in &mut running {
        if matches!(event, Event::Permission { .. }) {
            drop(speaker.take());
        }
        events.push(event);
    }
    assert_eq!(texts(&events), ["deny"]);
    assert_eq!(ended(&events, &End::Done), 1);
}

/// A run leaves nothing behind, however it ends: its program ends by itself
/// and leaves a process running, or the caller lets go of a program that
/// runs with a process it started.
#[test]
fn a_run_leaves_nothing_behind() {
    let ticks = Path::new(env!("CARGO_TARGET_TMPDIR")).join("run-ticks");
    let _ = fs::remove_file(&ticks);
    let leaves = format!("leave {}", ticks.display());
    let (_speaker, mut running) = run(Some("go"), &leaves).start().unwrap();
    let events: Vec<Event> = running.by_ref().collect();
    assert_eq!(ended(&events, &End::Done), 1);
    // Once the events are over, so is everything of the run.
    assert!(!ticks::go_on(&ticks));
    assert_eq!(running.ended().unwrap().code(), Some(0));

    fs::remove_file(&ticks).unwrap();
    let goes_on = format!("tick {}", ticks.display());
    let (_speaker, mut running) = run(Some("go"), &goes_on).start().unwrap();
    assert_eq!(running.next(), Some(Event::Conversation("0b0d".into())));
    assert!(ticks::go_on(&ticks));
    drop(running);
    assert!(!ticks::go_on(&ticks));
}

/// An errand leaves nothing behind either, and its end waits for its
/// program alone: not for a process that the program left running, which
/// holds what the program wrote open.
#[test]
fn an_errand_ends_with_its_program_and_leaves_nothing_behind() {
    let ticks = Path::new(env!("CARGO_TARGET_TMPDIR")).join("errand-ticks");
    let _ = fs::remove_file(&ticks);
    let mut account = run(None, "");
    let leaves = format!("leave {}", ticks.display());
    account.env.insert("STAND_IN".into(), leaves);
    let started = Instant::now();
    let read = account.errand(Operation::Read).unwrap();
    assert_eq!(read.link(), None);
    let outcome = read.ended().unwrap();
    assert!(matches!(outcome, Outcome::Limits(limits) if limits.len() == 2));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!ticks::go_on(&ticks));
}

/// Non-blocking and timed polling report empty/timeout while the program is
/// idle, deliver events once available, and report disconnected once over.
#[test]
fn polling_events_without_blocking_reports_idle_then_events_then_end() {
    let (speaker, mut running) = run(None, "chat").start().unwrap();
    // Wait for the initial conversation id.
    let first = running.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(first, Event::Conversation("0b0d".into()));
    // Idle chat: no event waiting yet.
    assert_eq!(running.try_next(), Err(TryRecvError::Empty));
    assert_eq!(
        running.recv_timeout(Duration::from_millis(30)),
        Err(RecvTimeoutError::Timeout)
    );
    speaker.ask(Request::Message("hello".into()));
    let text = running.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(text, Event::Text("heard hello of 5".into()));
    drop(speaker);
    // Drain remaining events until disconnected.
    let mut saw_ended = false;
    loop {
        match running.recv_timeout(Duration::from_secs(5)) {
            Ok(Event::Ended(End::Done)) => saw_ended = true,
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => panic!("run did not end"),
        }
    }
    assert!(saw_ended);
    assert_eq!(running.try_next(), Err(TryRecvError::Disconnected));
    assert!(running.ended().unwrap().success());
}

/// `Run::status` reports missing binaries, `--version` output for installed
/// binaries, and distinguishes signed-out, subscription, and discouraged API
/// key modes without reading credential contents.
#[test]
fn status_reports_installation_version_and_auth_modes() {
    let dir = env::temp_dir().join(format!("agent-status-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // Missing binary in an empty home -> not installed, signed out.
    let mut missing = Run::new(Cli::ClaudeCode);
    missing.program = Some(dir.join("no-such-binary"));
    missing.home = Some(dir.clone());
    missing
        .env
        .insert("ANTHROPIC_API_KEY".into(), String::new());
    let st = missing.status();
    assert!(!st.installed);
    assert_eq!(st.version, None);
    assert_eq!(st.auth, agent::AuthMode::SignedOut);

    // Creating the subscription login file switches auth to Subscription.
    let login = dir.join(Cli::ClaudeCode.needs().login);
    fs::create_dir_all(login.parent().unwrap()).unwrap();
    fs::write(&login, "{}").unwrap();
    let st = missing.status();
    assert_eq!(st.auth, agent::AuthMode::Subscription);

    // An active API key overrides subscription and carries the discouragement warning.
    missing
        .env
        .insert("ANTHROPIC_API_KEY".into(), "sk-test".into());
    let st = missing.status();
    assert_eq!(
        st.auth,
        agent::AuthMode::ApiKey {
            source: Some("ANTHROPIC_API_KEY".into()),
            warning: agent::API_KEY_WARNING.into(),
        }
    );

    // An existing binary (`echo` on Unix) is reported installed with its version line.
    #[cfg(unix)]
    {
        let mut present = Run::new(Cli::Codex);
        present.program = Some(PathBuf::from("echo"));
        present.home = Some(dir.clone());
        present.env.insert("OPENAI_API_KEY".into(), String::new());
        let st = present.status();
        assert!(st.installed);
        assert!(st.version.as_deref().is_some_and(|v| !v.is_empty()));
        assert_eq!(st.auth, agent::AuthMode::SignedOut);

        // `Operation::Read` reports `Outcome::ApiKey` when a CLI reports no
        // subscription login while an API-key env var is active.
        let mut api_read = Run::new(Cli::Antigravity);
        api_read.program = Some(PathBuf::from("/bin/sh"));
        api_read.home = Some(dir.clone());
        api_read
            .env
            .insert("GEMINI_API_KEY".into(), "test-key".into());
        // `sh` receives `usage --json` which fails unless we pass a small script;
        // write a 2-line stand-in that prints `agy usage --json`'s signed-out error.
        let script = dir.join("fake-agy");
        fs::write(
            &script,
            "#!/bin/sh\necho 'Error: Please sign in to view account usage.'\nexit 1\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        api_read.program = Some(script);
        assert_eq!(
            api_read.errand(Operation::Read).unwrap().ended().unwrap(),
            Outcome::ApiKey {
                source: Some("GEMINI_API_KEY".into()),
                warning: agent::API_KEY_WARNING.into(),
            }
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Concurrent Antigravity runs sharing one home folder write `settings.json`
/// and `hooks.json` atomically so no reader observes truncated JSON and no
/// temporary files are left behind.
#[cfg(unix)]
#[test]
fn concurrent_antigravity_home_writes_are_atomic() {
    use std::os::unix::fs::PermissionsExt;
    use std::thread;

    let home = env::temp_dir().join(format!("agent-atomic-home-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();

    let fake_agy = home.join("fake-agy");
    fs::write(
        &fake_agy,
        r#"#!/usr/bin/env python3
import json, os, sys
h = os.environ["HOME"]
for rel in (".gemini/antigravity-cli/settings.json", ".gemini/config/hooks.json"):
    with open(os.path.join(h, rel), "r", encoding="utf-8") as f:
        json.load(f)
for line in sys.stdin:
    msg = json.loads(line)
    mid = msg.get("id")
    m = msg.get("method")
    if m == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
    elif m == "session/new":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "s1"}}), flush=True)
    elif m == "session/set_config_option":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
    elif m == "session/prompt":
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}), flush=True)
"#,
    )
    .unwrap();
    fs::set_permissions(&fake_agy, fs::Permissions::from_mode(0o755)).unwrap();

    let handles: Vec<_> = (0..8)
        .map(|i| {
            let home = home.clone();
            let fake_agy = fake_agy.clone();
            thread::spawn(move || {
                let mut r = Run::new(Cli::Antigravity);
                r.program = Some(fake_agy);
                r.home = Some(home);
                r.prompt = Some("ping".into());
                r.conversation.permissions = agent::Permissions::Restricted {
                    rules: Vec::new(),
                    search: i % 2 == 0,
                    subagents: i % 3 == 0,
                };
                let (_speaker, mut running) = r.start().unwrap();
                let events: Vec<Event> = running.by_ref().collect();
                assert!(events.contains(&Event::Ended(End::Done)), "{events:?}");
                assert!(running.ended().unwrap().success());
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }

    // No `.tmp.` files remain in either directory.
    for rel in [".gemini/antigravity-cli", ".gemini/config"] {
        for entry in fs::read_dir(home.join(rel)).unwrap() {
            let name = entry.unwrap().file_name();
            let name = name.to_string_lossy();
            assert!(!name.contains(".tmp."), "leaked temp file: {name}");
        }
    }
    let _ = fs::remove_dir_all(&home);
}

/// Large Claude Code `instructions` (> 64 KiB, here 150 KiB exceeding Linux's
/// 128 KiB `MAX_ARG_STRLEN`) spill to a private temporary file passed via
/// `--append-system-prompt-file` and are removed once the run finishes.
#[test]
fn large_claude_instructions_spill_to_temp_file_and_clean_up() {
    let instructions = format!("echo-instructions-len {}", "x".repeat(150 * 1024));
    let expected_len = instructions.len();
    let (_speaker, mut running) = run(Some("go"), &instructions).start().unwrap();
    let events: Vec<Event> = running.by_ref().collect();
    let line = texts(&events)
        .into_iter()
        .find(|t| t.starts_with("len="))
        .expect("stand-in reported instructions length");
    let (len_part, file_part) = line.split_once(" file=").unwrap();
    assert_eq!(len_part, format!("len={expected_len}"));
    assert!(
        !file_part.is_empty(),
        "expected --append-system-prompt-file"
    );
    let prompt_file = PathBuf::from(file_part);
    assert!(running.ended().unwrap().success());
    assert!(
        !prompt_file.exists(),
        "temporary prompt file should be removed after run: {}",
        prompt_file.display()
    );
}
