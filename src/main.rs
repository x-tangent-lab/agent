//! The `agent` command: runs the program of a CLI as its chain of files
//! and operations describes, and prints what the agent says, one event on
//! each line. In a chat, it reads
//! what to ask of the agent on its input, one request on each line.

use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::io::{self, BufRead, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitCode;
use std::thread;

use agent::{Request, Run, Speaker};

fn main() -> ExitCode {
    let chain = cli_support::chain("agent", &["run"], env::args_os().skip(1));
    let status = chain.map_err(Into::into).and_then(|(_, chain)| run(&chain));
    ExitCode::from(status.unwrap_or_else(|error| {
        eprintln!("agent: {error}");
        cli_support::FAILED
    }))
}

/// Runs what a chain describes, and returns the status to end with, which
/// says how the program ended.
fn run(chain: &[OsString]) -> Result<u8, Box<dyn Error>> {
    let run: Run = cli_support::described(chain)?;
    let started = run.start();
    let (speaker, mut running) =
        started.map_err(|error| format!("{}: {error}", run.program.display()))?;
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
    let ended = running.ended()?;
    let exited = ended.code().map(cli_support::exited);
    let signaled = || ended.signal().map(cli_support::signaled);
    Ok(exited.or_else(signaled).unwrap_or(cli_support::FAILED))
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
