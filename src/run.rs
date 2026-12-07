//! A run of the program of a CLI: starts it, carries bytes between it and
//! the session or the errand that speaks to it, and tells the caller what
//! it says.
//!
//! Nothing here waits on one side while the other has something to say: a
//! program that writes before it reads, or that never reads, holds nothing
//! up.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;
use std::{env, fs, io};

use crate::account::{API_KEY_WARNING, AuthMode, CliStatus, plain};
use crate::os;
use crate::{
    Cli, Conversation, Decision, Errand, Error, Event, Link, Message, Mode, ModelInfo, Models,
    Operation, Outcome, Session,
};

/// A run of the program of a CLI.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct Run {
    pub cli: Cli,
    /// The program of the CLI: a path, or a name that is looked for where
    /// the system looks for programs. `None` is the one that its makers
    /// install, by its name.
    #[cfg_attr(feature = "serde", serde(default))]
    pub program: Option<PathBuf>,
    /// Arguments of the CLI's own, for what the library has no word for.
    /// They follow the ones that the library gives.
    #[cfg_attr(feature = "serde", serde(default))]
    pub arguments: Vec<String>,
    /// Variables to add to the environment of the caller, which the
    /// program gets, or to give another value there.
    #[cfg_attr(feature = "serde", serde(default))]
    pub env: BTreeMap<String, String>,
    /// The folder the program starts in, which is where the conversation
    /// takes place. `None` is the folder of the caller.
    #[cfg_attr(feature = "serde", serde(default))]
    pub cwd: Option<PathBuf>,
    /// The home folder of the program, which it gets as `HOME`, and where
    /// the run writes the files that set it to ask before everything. A CLI
    /// that needs such files needs one: they take the place of what was
    /// there. `None` is the home folder of the caller.
    #[cfg_attr(feature = "serde", serde(default))]
    pub home: Option<PathBuf>,
    /// The one prompt of a one-shot run. `None` runs a chat: the program
    /// then takes what the caller asks for through a [`Speaker`].
    #[cfg_attr(feature = "serde", serde(default))]
    pub prompt: Option<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub conversation: Conversation,
}

/// What the caller of a chat asks for.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Request {
    /// A plain-text message for the agent, which starts a turn.
    Message(String),
    /// A structured message (text and/or images) for the agent, which starts a
    /// turn.
    Send(Message),
    /// The answer to the request for a permission that an
    /// [`Event::Permission`] carried, with the id it had. It does nothing
    /// when no request with this id waits for an answer.
    Answer { request: String, decision: Decision },
    /// The reply to questions that an [`Event::Question`] carried, with the
    /// id it had. `answers` maps each question's id to its chosen option(s)
    /// or free-form text; `None` declines the question.
    Reply {
        request: String,
        #[cfg_attr(feature = "serde", serde(default))]
        answers: Option<BTreeMap<String, Vec<String>>>,
    },
    /// Stop the turn, which then ends as interrupted.
    Interrupt,
    /// Switch the model for subsequent turns of a chat.
    SetModel(String),
    /// Switch the reasoning effort level for subsequent turns of a chat.
    SetEffort(String),
}

/// What the caller of a chat speaks to the agent through.
///
/// Dropping it ends the chat, and cuts nothing short: the turns that were
/// asked for run to their end, then the program's input is closed, and the
/// program ends by itself. What the agent asks for meanwhile is denied,
/// since nobody is left to answer. A one-shot run takes nothing after its
/// prompt, and what is asked of it is lost.
#[derive(Debug)]
pub struct Speaker {
    requests: Sender<Request>,
    wake: os::Wake,
}

impl Speaker {
    /// Asks for something. It is written to the program when the program
    /// can take it, and this does not wait for that.
    pub fn ask(&self, request: Request) {
        if self.requests.send(request).is_ok() {
            self.wake.notify();
        }
    }
}

/// A run that has started.
///
/// It gives what the program says, in the order it says it, and waits for
/// the next thing when asked for it. It gives nothing more once the run is
/// over. The run goes on whether its events are taken or not.
///
/// A run leaves nothing behind. When the program has ended, the processes
/// it started are killed. Dropping the run kills the program and those
/// processes, and returns once that is done. And they are killed when the
/// caller itself is gone, however that happened.
#[derive(Debug)]
pub struct Running {
    events: Receiver<Event>,
    /// The run is ended when this is dropped.
    stop: Option<os::Stop>,
    /// The thread that carries the run.
    carrier: Option<JoinHandle<io::Result<ExitStatus>>>,
}

impl Run {
    /// A chat with the program of a CLI that its makers install, in the
    /// folder and with the environment of the caller, and with what the CLI
    /// chooses for the rest.
    pub fn new(cli: Cli) -> Run {
        Run {
            cli,
            program: None,
            arguments: Vec::new(),
            env: BTreeMap::new(),
            cwd: None,
            home: None,
            prompt: None,
            conversation: Conversation::default(),
        }
    }

    /// Starts the program, with the arguments of its conversation, the
    /// files of its home folder, and the environment that keeps it from
    /// updating itself. Its standard error is the caller's own.
    pub fn start(&self) -> Result<(Speaker, Running), Error> {
        let mode = match self.prompt {
            Some(_) => Mode::OneShot,
            None => Mode::Chat,
        };
        let here = env::current_dir()?;
        let folder = self
            .cwd
            .as_ref()
            .map_or_else(|| here.clone(), |cwd| here.join(cwd));
        let mut session = Session::new(self.cli, mode, &self.conversation, &folder);
        if !session.files().is_empty() {
            let Some(home) = &self.home else {
                return Err(Error::MissingHome { cli: self.cli });
            };
            for (path, content) in session.files() {
                let path = home.join(path);
                if let Some(folder) = path.parent() {
                    fs::create_dir_all(folder)?;
                }
                fs::write(path, content)?;
            }
        }
        let (requests, asked) = mpsc::channel();
        let (events, told) = mpsc::channel();

        let mut unwritten = session.opening();
        if let Some(prompt) = &self.prompt {
            unwritten.extend(session.message(prompt));
        }
        let mut program = self.command(session.arguments());
        program.args(&self.arguments);
        let (wake, stop, carrier) = os::start_session(
            program,
            session,
            unwritten,
            self.prompt.is_none(),
            asked,
            events,
        )?;
        let speaker = Speaker { requests, wake };
        let running = Running {
            events: told,
            stop: Some(stop),
            carrier: Some(carrier),
        };
        Ok((speaker, running))
    }

    /// The program that the run starts: the one it names, or the one of its
    /// CLI.
    pub fn binary(&self) -> PathBuf {
        self.program
            .clone()
            .unwrap_or_else(|| PathBuf::from(self.cli.program()))
    }

    /// The program with these arguments, in the folder, the home folder and
    /// the environment of the run, with what keeps it from updating itself.
    /// A home folder that the run names is the one where it keeps all it
    /// keeps.
    fn command(&self, arguments: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Command {
        let needs = self.cli.needs();
        let mut program = Command::new(self.binary());
        program
            .args(arguments)
            .envs(needs.no_update.iter().copied())
            .envs(&self.env);
        if let Some(home) = &self.home {
            for variable in needs.elsewhere {
                program.env_remove(variable);
            }
            os::set_home(&mut program, home);
        }
        if let Some(cwd) = &self.cwd {
            program.current_dir(cwd);
        }
        program
    }

    /// Opens the CLI's own screen in the terminal of the caller, for the
    /// conversation of the run, and waits for the person to leave it. The
    /// program has the terminal, and stays in the group of the caller that
    /// the terminal serves: what it starts there is the person's. Its
    /// prompt does not count.
    pub fn terminal(&self) -> Result<ExitStatus, Error> {
        let arguments = self.cli.screen(&self.conversation)?;
        let mut program = self.command(arguments);
        Ok(program.args(&self.arguments).status()?)
    }

    /// Starts an errand on the account of the home folder of the run, with
    /// its program, its folder and its environment. Its conversation, its
    /// prompt and the arguments of the CLI's own do not count. What the
    /// program writes on its standard error is read with what it writes on
    /// its standard output.
    pub fn errand(&self, operation: Operation) -> Result<Doing, Error> {
        let errand = Errand::new(self.cli, operation);
        let program = self.command(errand.arguments());
        let (handle, links) = os::start_errand(program, errand)?;
        Ok(Doing { handle, links })
    }

    /// Queries the available models and reasoning effort levels offered by
    /// this CLI, leaving no background process behind.
    pub fn models(&self) -> Result<Vec<ModelInfo>, Error> {
        let mut probe = Models::new(self.cli);
        let program = self.command(probe.arguments());
        let opening = probe.opening();
        let done_initially = probe.done_writing();
        let succeeded = os::run_short(program, opening, done_initially, |bytes| {
            probe.read(bytes);
            probe.done_writing()
        })?;
        probe.outcome(succeeded)
    }

    /// Probes whether the CLI binary is installed, its `--version` line, and
    /// its detected authentication mode (subscription first; API key allowed
    /// with a discouragement warning). Runs offline without spending tokens or
    /// reading credential contents.
    pub fn status(&self) -> CliStatus {
        let program = self.binary();
        let mut output = Vec::new();
        let ran = os::run_short(self.command(["--version"]), Vec::new(), true, |bytes| {
            output.extend_from_slice(bytes);
            true
        });
        let (installed, version) = match ran {
            Ok(_) => {
                let text = String::from_utf8_lossy(&output);
                let line = text
                    .lines()
                    .map(|l| plain(l.trim_end_matches('\r')))
                    .map(|l| l.trim().to_owned())
                    .find(|l| !l.is_empty());
                (true, line)
            }
            Err(_) => (false, None),
        };
        let auth = self.detect_auth();
        CliStatus {
            cli: self.cli,
            program,
            installed,
            version,
            auth,
        }
    }

    /// Effective home folder for this run: explicit `home`, or the process's
    /// `HOME` / `USERPROFILE`.
    pub(crate) fn effective_home(&self) -> Option<PathBuf> {
        self.home.clone().or_else(|| {
            env::var_os("HOME")
                .or_else(|| env::var_os("USERPROFILE"))
                .map(PathBuf::from)
        })
    }

    /// Detects the active authentication mode without reading any secret
    /// values: checks API-key environment variables (which override
    /// subscriptions in each CLI), then the subscription login file on disk.
    fn detect_auth(&self) -> AuthMode {
        let needs = self.cli.needs();
        for &var in needs.api_key_env {
            let active = match self.env.get(var) {
                Some(val) => !val.is_empty(),
                None => env::var_os(var).is_some_and(|val| !val.is_empty()),
            };
            if active {
                return AuthMode::ApiKey {
                    source: Some(var.to_owned()),
                    warning: API_KEY_WARNING.to_owned(),
                };
            }
        }
        if let Some(home) = self.effective_home()
            && home.join(needs.login).exists()
        {
            return AuthMode::Subscription;
        }
        AuthMode::SignedOut
    }
}

/// An errand on the account of a home folder that has started.
///
/// It leaves nothing behind, as a [`Running`] does: dropping it kills the
/// program and what it started, and returns once that is done.
#[derive(Debug)]
pub struct Doing {
    handle: os::DoingHandle,
    /// Where to sign in, once the program of a sign-in has said it.
    links: Receiver<Link>,
}

impl Doing {
    /// Waits for where to sign in, which the program of a sign-in says
    /// first. It is `None` once the program has ended without saying it, as
    /// the program of another errand does.
    pub fn link(&self) -> Option<Link> {
        self.links.recv().ok()
    }

    /// Waits up to `timeout` for where to sign in.
    pub fn link_timeout(&self, timeout: Duration) -> Result<Link, RecvTimeoutError> {
        self.links.recv_timeout(timeout)
    }

    /// Gives the program of a sign-in the code that its page gave.
    pub fn code(&self, code: &str) {
        self.handle.code(code);
    }

    /// Waits for the program to end by itself, and says what came of the
    /// errand, or why it failed. Nothing of it is left then.
    pub fn ended(mut self) -> Result<Outcome, Error> {
        self.handle.ended()
    }
}

impl Iterator for Running {
    type Item = Event;

    /// Waits for the next thing that the program says. It is `None` once
    /// the program has ended.
    fn next(&mut self) -> Option<Event> {
        self.events.recv().ok()
    }
}

impl Running {
    /// Takes the next event if one is already waiting, without blocking.
    pub fn try_next(&mut self) -> Result<Event, TryRecvError> {
        self.events.try_recv()
    }

    /// Waits up to `timeout` for the next event.
    pub fn recv_timeout(&mut self, timeout: Duration) -> Result<Event, RecvTimeoutError> {
        self.events.recv_timeout(timeout)
    }

    /// Waits for the program to end by itself, and says how it ended.
    /// Nothing of the run is left then. The events that were not taken are
    /// lost.
    ///
    /// The program of a chat ends once the caller has let go of the
    /// [`Speaker`].
    pub fn ended(mut self) -> Result<ExitStatus, Error> {
        let carried = self.carrier.take().map(JoinHandle::join);
        match carried {
            Some(Ok(ended)) => Ok(ended?),
            _ => Err(io::Error::other("the thread that carried the run is gone").into()),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(carrier) = self.carrier.take() {
            let _ = carrier.join();
        }
    }
}
