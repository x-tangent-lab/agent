//! The `agent` command, run as a user runs it on a stand-in for the program
//! of Claude Code: the lines of a chat, `clic` v1 config/override handling,
//! and the status the command ends with.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod ticks;

/// Builds a command for `agent` without inheriting host `AGENT_*` variables
/// (such as GitHub Actions' `AGENT_TOOLSDIRECTORY`).
fn agent_cmd() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_agent"));
    for (key, _) in env::vars_os() {
        if key.to_str().is_some_and(|k| k.starts_with("AGENT_")) {
            cmd.env_remove(key);
        }
    }
    cmd
}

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

/// Runs the command on a config file with nothing to read. Returns its status,
/// and what it wrote on its standard error.
fn run(file: &Path) -> (Option<i32>, String) {
    let command = agent_cmd()
        .args(["run", "-c"])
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
    let mut command = agent_cmd()
        .args(["run", "-c"])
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
/// the number of the signal that ended it. It ends with 125 when it cannot
/// start the program, with 1 on config/validation errors, and with 2 on CLI
/// usage errors.
#[test]
fn it_ends_as_its_program_ended_and_reports_launch_config_and_usage_errors() {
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

    // A key of the conversation written at the root, an unknown CLI, and
    // invalid permissions exit with 1 (`clic::exit::ERROR`).
    for (name, wrong, said) in [
        (
            "key",
            "cli = \"codex\"\nprogram = \"codex\"\nmodel = \"x\"\n",
            "unknown field `model`",
        ),
        (
            "cli",
            "cli = \"gemini\"\nprogram = \"gemini\"\n",
            "unknown cli `gemini`",
        ),
        (
            "permissions",
            "cli = \"codex\"\nprogram = \"codex\"\n[conversation]\npermissions = \"all\"\n",
            r#"string "all", expected "everything""#,
        ),
        (
            "rule-target",
            "cli = \"codex\"\n[conversation.permissions.rules.bad]\nkind = \"read\"\ndomain = \"example.org\"\ndecision = \"allow\"\n",
            "`domain` is for a rule of kind `fetch`",
        ),
        (
            "rule-empty-command",
            "cli = \"codex\"\n[conversation.permissions.rules.bad]\nkind = \"command\"\ncommand = \"   \"\ndecision = \"allow\"\n",
            "`command` holds no word",
        ),
    ] {
        let file = written(name, wrong);
        let (status, errors) = run(&file);
        assert_eq!(status, Some(1), "{name}: {errors}");
        assert!(errors.contains(&file.display().to_string()), "{errors}");
        assert!(errors.contains(said), "{errors}");
    }

    // Unknown flag exits with 2 (`clic::exit::USAGE`).
    let bad = agent_cmd()
        .args(["run", "--no-such-flag"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

/// A command that is killed leaves nothing behind: its program is ended,
/// and what the program started with it.
#[test]
fn a_command_that_is_killed_leaves_nothing_behind() {
    let ticks = Path::new(env!("CARGO_TARGET_TMPDIR")).join("command-ticks");
    let _ = fs::remove_file(&ticks);
    let goes_on = format!("tick {}", ticks.display());
    let mut command = agent_cmd()
        .args(["run", "-c"])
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
/// and the folder that the description names. Config files, flags, bare
/// `key=value` overrides, and env vars layer cleanly, and each path starts
/// where it is written.
#[test]
fn arguments_variables_and_a_folder_of_the_description_reach_the_program() {
    let folder = fs::canonicalize(env!("CARGO_TARGET_TMPDIR")).unwrap();
    // The file gives the folder, which starts where the file is. The rest
    // comes as bare overrides and flags, where a path starts where the command
    // is typed.
    let text = "cli = \"claude-code\"\ncwd = \".\"\n\n[env]\nSTAND_IN = \"of the file\"\n";
    let command = agent_cmd()
        .args(["run", "-c"])
        .arg(written("around", text))
        .args([
            "program=tests/stand-in/claude",
            "--arguments=--say=extra",
            "prompt=where?",
            "--env.STAND_IN=set",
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

    // Built-in `clic` features (`--help`, `--print-config`, JSON config) work.
    let json_cfg = Path::new(env!("CARGO_TARGET_TMPDIR")).join("command-json.json");
    fs::write(
        &json_cfg,
        r#"{"cli":"claude-code","conversation":{"permissions":"everything"}}"#,
    )
    .unwrap();
    let printed = agent_cmd()
        .args(["-c"])
        .arg(&json_cfg)
        .args(["--print-config", "run"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(printed.status.code(), Some(0));
    let out = String::from_utf8(printed.stdout).unwrap();
    assert!(out.contains("cli = \"claude-code\""), "{out}");
    assert!(out.contains("permissions = \"everything\""), "{out}");

    // Non-exclusive top-level CLI remaps and short flags (`-p`, `-m`, `-e`,
    // `-r`) map into `[conversation]` while canonical `--conversation.*` flags
    // and `--unset` by alias continue to work.
    let remapped = agent_cmd()
        .args([
            "run",
            "--cli=claude-code",
            "--program=tests/stand-in/claude",
            "-p",
            "hello",
            "-m",
            "haiku",
            "-e",
            "low",
            "-r",
            "0b0d",
            "--fork-session",
            "--instructions=none",
            "--stream=both",
            "--permissions=everything",
            "--output-schema={\"type\":\"object\"}",
            "--used.input=12",
            "--mcp-servers.docs.transport=http",
            "--mcp-servers.docs.url=https://example.com",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        remapped.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&remapped.stderr)
    );
    let remapped_out = String::from_utf8(remapped.stdout).unwrap();
    assert!(
        remapped_out.contains(r#"{"usage":{"input":24,"cached":0,"stored":0,"output":3}}"#),
        "{remapped_out}"
    );

    let unset_alias = agent_cmd()
        .args([
            "run",
            "cli=codex",
            "--conversation.model=gpt-5",
            "--unset",
            "model",
            "effort=high",
            "--permissions.subagents=true",
            "--print-config",
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(unset_alias.status.code(), Some(0));
    let unset_out = String::from_utf8(unset_alias.stdout).unwrap();
    assert!(!unset_out.contains("model ="), "{unset_out}");
    assert!(unset_out.contains("effort = \"high\""), "{unset_out}");
    assert!(unset_out.contains("subagents = true"), "{unset_out}");
}
