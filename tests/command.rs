//! The `agent` command, run as a user runs it on a stand-in for the program
//! of Claude Code: the lines of a chat, and the status the command ends
//! with.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use test_support::ticks;

/// The file of a run of the stand-in, which does what these instructions
/// name: a chat when it has no prompt.
fn file(name: &str, prompt: Option<&str>, instructions: &str) -> PathBuf {
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/stand-in/claude");
    let prompt = prompt.map_or(String::new(), |prompt| format!("prompt = \"{prompt}\"\n"));
    let text = format!(
        "cli = \"claude-code\"\nprogram = \"{}\"\n{prompt}\n\
         [conversation]\ninstructions = \"{instructions}\"\n",
        program.display()
    );
    written(name, &text)
}

/// A file that holds this text.
fn written(name: &str, text: &str) -> PathBuf {
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("command-{name}.toml"));
    fs::write(&file, text).unwrap();
    file
}

/// Runs the command on a file with nothing to read. Returns its status,
/// and what it wrote on its standard error.
fn run(file: &Path) -> (Option<i32>, String) {
    let command = Command::new(env!("CARGO_BIN_EXE_agent"))
        .arg("run")
        .arg(file)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let errors = String::from_utf8(command.stderr).unwrap();
    (command.status.code(), errors)
}

/// A chat is a line for each request on the input of the command, and a
/// line for each event on its output, until the input ends. A line that is
/// not a request is said, and the chat goes on.
#[test]
fn a_chat_reads_requests_and_prints_events_line_by_line_until_its_input_ends() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agent"))
        .arg("run")
        .arg(file("chat", None, "chat"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = command.stdin.take().unwrap();
    let mut lines = BufReader::new(command.stdout.take().unwrap()).lines();
    let mut line = || lines.next().expect("a line").unwrap();

    writeln!(input, "nonsense\n\n{{\"message\":\"ask\"}}").unwrap();
    assert_eq!(line(), r#"{"conversation":"0b0d"}"#);
    let asked = concat!(
        r#"{"permission":{"id":"p1","action":{"command":"rm -r build"},"#,
        r#""tool":"Bash","input":{"command":"rm -r build"}}}"#,
    );
    assert_eq!(line(), asked);
    writeln!(
        input,
        r#"{{"answer":{{"request":"p1","decision":"allow"}}}}"#
    )
    .unwrap();
    assert_eq!(line(), r#"{"text":"allow"}"#);
    let usage = r#"{"usage":{"input":12,"cached":0,"stored":0,"output":3}}"#;
    assert_eq!(line(), usage);
    assert_eq!(line(), r#"{"ended":"done"}"#);

    writeln!(input, "{{\"message\":\"wait\"}}\n\"interrupt\"").unwrap();
    // The count of the conversation, both turns of it.
    let usage = r#"{"usage":{"input":24,"cached":0,"stored":0,"output":6}}"#;
    assert_eq!(line(), usage);
    assert_eq!(line(), r#"{"ended":"interrupted"}"#);

    drop(input);
    assert!(lines.next().is_none());
    assert_eq!(command.wait().unwrap().code(), Some(0));
    let mut errors = String::new();
    let mut written = command.stderr.take().unwrap();
    written.read_to_string(&mut errors).unwrap();
    assert!(
        errors.starts_with("agent: not a request: nonsense: ") && errors.lines().count() == 1,
        "{errors}"
    );
}

/// The command ends as its program ended: with its code, and with 128 plus
/// the number of the signal that ended it. It ends with 125, and says why,
/// when it cannot run what the file describes.
#[test]
fn it_ends_as_its_program_ended_and_with_125_when_it_cannot_run_it() {
    assert_eq!(
        run(&file("done", Some("go"), "none")),
        (Some(0), String::new())
    );
    assert_eq!(
        run(&file("code", Some("go"), "exit 3")),
        (Some(3), String::new())
    );
    let terminated = 128 + 15;
    assert_eq!(
        run(&file("signal", Some("go"), "killed")),
        (Some(terminated), String::new())
    );

    let nowhere = "cli = \"codex\"\nprogram = \"/nowhere/codex\"\n";
    let (status, errors) = run(&written("nowhere", nowhere));
    assert_eq!(status, Some(125));
    assert!(errors.starts_with("agent: /nowhere/codex: "), "{errors}");

    // A key of the conversation that is written beside it, and a way to
    // use a CLI that there is not.
    for (name, wrong, said) in [
        (
            "key",
            "cli = \"codex\"\nprogram = \"codex\"\nmodel = \"x\"\n",
            "unknown field `model`",
        ),
        (
            "cli",
            "cli = \"gemini\"\nprogram = \"gemini\"\n",
            "unknown variant `gemini`",
        ),
        (
            "permissions",
            "cli = \"codex\"\nprogram = \"codex\"\n[conversation]\npermissions = \"all\"\n",
            r#"string "all", expected "everything""#,
        ),
    ] {
        let file = written(name, wrong);
        let (status, errors) = run(&file);
        assert_eq!(status, Some(125));
        assert!(
            errors.starts_with(&format!("agent: {}: ", file.display())),
            "{errors}"
        );
        assert!(errors.contains(said), "{errors}");
    }
}

/// A command that is killed leaves nothing behind: its program is ended,
/// and what the program started with it.
#[test]
fn a_command_that_is_killed_leaves_nothing_behind() {
    let ticks = Path::new(env!("CARGO_TARGET_TMPDIR")).join("command-ticks");
    let _ = fs::remove_file(&ticks);
    let goes_on = format!("tick {}", ticks.display());
    let mut command = Command::new(env!("CARGO_BIN_EXE_agent"))
        .arg("run")
        .arg(file("killed", Some("go"), &goes_on))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    assert!(ticks::go_on(&ticks));
    command.kill().unwrap();
    command.wait().unwrap();
    assert!(!ticks::go_on(&ticks));
}

/// What the library has no word for passes through: arguments of the CLI's
/// own follow the ones of the library, and the program gets the variables
/// and the folder that the description names. The description is what a
/// file and operations leave together, and each path starts where it is
/// written: at the folder of the file, or where the command is typed.
#[test]
fn arguments_variables_and_a_folder_of_the_description_reach_the_program() {
    let folder = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).unwrap();
    // The file gives the folder, which starts where the file is. The rest
    // comes as operations, where a path starts where the command is typed.
    let text = "cli = \"claude-code\"\ncwd = \".\"\n\n[env]\nSTAND_IN = \"of the file\"\n";
    let command = Command::new(env!("CARGO_BIN_EXE_agent"))
        .arg("run")
        .arg(written("around", text))
        .args([
            "program=tests/stand-in/claude",
            "arguments=[\"--say=extra\"]",
            "prompt=where?",
            "~env.STAND_IN=set",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::null())
        .env("STAND_IN", "of the caller")
        .output()
        .unwrap();
    let printed = String::from_utf8(command.stdout).unwrap();
    let texts: Vec<&str> = printed
        .lines()
        .filter(|line| line.contains("text"))
        .collect();
    let said = format!(r#"{{"text":"{} set"}}"#, folder.display());
    assert_eq!(texts, [r#"{"text":"extra"}"#, said.as_str()]);
    assert_eq!(command.status.code(), Some(0));
}
