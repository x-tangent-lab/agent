//! The `agent` command: runs the program of a CLI as its chain of files
//! and operations describes, and prints what the agent says, one event on
//! each line. In a chat, it reads what to ask of the agent on its input,
//! one request on each line. Or it does an errand on the account of the
//! home folder that the chain names, and prints what came of it.

use std::env;
use std::error::Error;
use std::io::{self, BufRead, Write};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitCode, ExitStatus};
use std::thread;

use agent::{Error as AgentError, Link, Operation, Request, Run, Speaker};

fn main() -> ExitCode {
    let verbs = ["run", "terminal", "sign-in", "account", "sign-out"];
    let chain = clic::chain("agent", &verbs, env::args_os().skip(1));
    let status = chain.map_err(Into::into).and_then(|(verb, chain)| {
        let run: Run = clic::described(&chain)?;
        match verb {
            "terminal" => {
                let shown = run.terminal();
                let ended = shown.map_err(|error| failed(&run, error))?;
                Ok(status(ended))
            }
            "sign-in" => errand(&run, Operation::SignIn),
            "account" => errand(&run, Operation::Read),
            "sign-out" => errand(&run, Operation::SignOut),
            _ => converse(&run),
        }
    });
    ExitCode::from(status.unwrap_or_else(|error| {
        eprintln!("agent: {error}");
        clic::FAILED
    }))
}

/// Does an errand on the account of the home folder of a run, and prints
/// what came of it as a line of JSON. A sign-in prints where to sign in
/// first, and reads on the input of the command the code that its page
/// gives, when it gives one. Returns the status to end with: 1 when the
/// errand failed, whose reason is said.
fn errand(run: &Run, operation: Operation) -> Result<u8, Box<dyn Error>> {
    let started = run.errand(operation);
    let doing = started.map_err(|error| failed(run, error))?;
    let mut printed = io::stdout().lock();
    if let Some(link) = doing.link() {
        #[derive(serde::Serialize)]
        struct Said<'a> {
            link: &'a Link,
        }
        writeln!(printed, "{}", serde_json::to_string(&Said { link: &link })?)?;
        printed.flush()?;
        if link.code.is_none() {
            let mut code = String::new();
            io::stdin().read_line(&mut code)?;
            doing.code(&code);
        }
    }
    match doing.ended() {
        Ok(outcome) => {
            writeln!(printed, "{}", serde_json::to_string(&outcome)?)?;
            Ok(0)
        }
        Err(AgentError::ErrandFailed(reason)) => {
            eprintln!("agent: {reason}");
            Ok(1)
        }
        Err(error) => Err(failed(run, error).into()),
    }
}

/// Runs a conversation, and returns the status to end with, which says how
/// the program ended.
fn converse(run: &Run) -> Result<u8, Box<dyn Error>> {
    let started = run.start();
    let (speaker, mut running) = started.map_err(|error| failed(run, error))?;
    if run.prompt.is_none() {
        // The chat ends with the input of the command: the thread then
        // lets go of what it speaks through.
        thread::Builder::new()
            .name("requests".into())
            .spawn(move || listen(&speaker))?;
    }

    // A reader that has left ends the run: nobody would know what the
    // agent does.
    let mut printed = io::stdout().lock();
    for event in &mut running {
        serde_json::to_writer(&mut printed, &event)?;
        writeln!(printed)?;
    }
    Ok(status(running.ended()?))
}

/// What could not be done with the program of a run.
fn failed(run: &Run, error: AgentError) -> String {
    format!("{}: {error}", run.binary().display())
}

/// The status to end with, which says how the program ended.
fn status(ended: ExitStatus) -> u8 {
    let exited = ended.code().map(clic::exited);
    #[cfg(unix)]
    let exited = exited.or_else(|| ended.signal().map(clic::signaled));
    exited.unwrap_or(clic::FAILED)
}

/// Reads the requests of a chat on the input of the command, one on each
/// line, until that input ends. A line that is not a request is said, and
/// the chat goes on.
fn listen(speaker: &Speaker) {
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        if !matches!(input.read_until(b'\n', &mut line), Ok(1..)) {
            return;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<Request>(&line) {
            Ok(request) => speaker.ask(request),
            Err(error) => {
                let line = String::from_utf8_lossy(&line);
                eprintln!("agent: not a request: {}: {error}", line.trim_end());
            }
        }
    }
}
