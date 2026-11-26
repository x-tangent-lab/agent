//! Runs of a stand-in for the program of Claude Code: what carrying a run
//! has to get right, whatever the program does. No test here needs a login
//! or uses a token.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use agent::{Cli, Conversation, Decision, End, Event, Request, Run};

/// A run of the stand-in, which does what these instructions name: a chat
/// when it has no prompt.
fn run(prompt: Option<&str>, instructions: &str) -> Run {
    Run {
        cli: Cli::ClaudeCode,
        program: Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stand-in/claude"),
        prompt: prompt.map(Into::into),
        conversation: Conversation {
            instructions: Some(instructions.into()),
            ..Conversation::default()
        },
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
            (Event::Permission { id, tool, input }, Some(asking)) => {
                assert_eq!((id.as_str(), tool.as_str()), ("p1", "Bash"));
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

/// Letting go of a run kills its program, wherever the program is.
#[test]
fn letting_go_of_a_run_kills_its_program() {
    let ticks = Path::new(env!("CARGO_TARGET_TMPDIR")).join("run-ticks");
    let _ = fs::remove_file(&ticks);
    let size = || fs::metadata(&ticks).map_or(0, |ticks| ticks.len());
    let instructions = format!("tick {}", ticks.display());
    let (_speaker, mut running) = run(Some("go"), &instructions).start().unwrap();
    assert_eq!(running.next(), Some(Event::Conversation("0b0d".into())));

    let asked = Instant::now();
    while size() == 0 {
        assert!(asked.elapsed() < Duration::from_secs(5), "no tick");
        thread::sleep(Duration::from_millis(10));
    }
    drop(running);
    let left = size();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(size(), left);
}
