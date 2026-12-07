//! A run of the program of a CLI: starts it, carries bytes between it and
//! the session or the errand that speaks to it, and tells the caller what
//! it says.
//!
//! Nothing here waits on one side while the other has something to say: a
//! program that writes before it reads, or that never reads, holds nothing
//! up.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{self, ErrorKind, PipeReader, PipeWriter, Read, Write, pipe};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::{env, fs};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, kill_process_group, pidfd_open};

use crate::{Cli, Conversation, Decision, Errand, Event, Link, Mode, Operation, Outcome, Session};

/// A run of the program of a CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct Run {
    pub cli: Cli,
    /// The program of the CLI: a path, or a name that is looked for where
    /// the system looks for programs. `None` is the one that its makers
    /// install, by its name, which an agent known by its protocol alone does
    /// not have.
    #[cfg_attr(feature = "serde", serde(default))]
    #[cfg_attr(feature = "serde", serde(deserialize_with = "crate::read::program"))]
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
    #[cfg_attr(feature = "serde", serde(deserialize_with = "crate::read::folder"))]
    pub cwd: Option<PathBuf>,
    /// The home folder of the program, which it gets as `HOME`, and where
    /// the run writes the files that set it to ask before everything. A CLI
    /// that needs such files needs one: they take the place of what was
    /// there. `None` is the home folder of the caller.
    #[cfg_attr(feature = "serde", serde(default))]
    #[cfg_attr(feature = "serde", serde(deserialize_with = "crate::read::folder"))]
    pub home: Option<PathBuf>,
    /// The one prompt of a one-shot run. `None` runs a chat: the program
    /// then takes what the caller asks for through a [`Speaker`].
    #[cfg_attr(feature = "serde", serde(default))]
    pub prompt: Option<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub conversation: Conversation,
}

/// What the caller of a chat asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Request {
    /// A message for the agent, which starts a turn.
    Message(String),
    /// The answer to the request for a permission that an
    /// [`Event::Permission`] carried, with the id it had. It does nothing
    /// when no request with this id waits for an answer.
    Answer { request: String, decision: Decision },
    /// Stop the turn, which then ends as interrupted.
    Interrupt,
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
    /// A byte tells the thread that carries the run that a request waits.
    /// Its end tells that none will come any more.
    wake: PipeWriter,
}

impl Speaker {
    /// Asks for something. It is written to the program when the program
    /// can take it, and this does not wait for that.
    pub fn ask(&self, request: Request) {
        if self.requests.send(request).is_ok() {
            // A pipe that is full already says that a request waits.
            let _ = (&self.wake).write(&[0]);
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
/// it started and left in its process group are killed. Dropping the run
/// kills the program and those processes, and returns once that is done.
/// And they are killed when the caller itself is gone, however that
/// happened. A process that has left the group is not: that is the one
/// way out.
#[derive(Debug)]
pub struct Running {
    events: Receiver<Event>,
    /// The run is ended when this is closed.
    stop: Option<PipeWriter>,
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
    pub fn start(&self) -> io::Result<(Speaker, Running)> {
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
                let needs = "needs a home folder of its own, where its settings take the place of \
                    the ones there";
                return Err(io::Error::other(format!("{:?} {needs}", self.cli)));
            };
            for (path, content) in session.files() {
                let path = home.join(path);
                if let Some(folder) = path.parent() {
                    fs::create_dir_all(folder)?;
                }
                fs::write(path, content)?;
            }
        }
        let (stopped, stop) = pipe()?;
        let (woken, wake) = pipe()?;
        never_wait(&woken)?;
        never_wait(&wake)?;
        let (requests, asked) = mpsc::channel();
        let (events, told) = mpsc::channel();

        let mut unwritten = session.opening();
        if let Some(prompt) = &self.prompt {
            unwritten.extend(session.message(prompt));
        }
        // The thread is there before the program, so that no program is
        // ever left with nothing that carries it.
        let (give, given) = mpsc::channel::<(Carrier, Group)>();
        let carrier = thread::Builder::new()
            .name("agent run".into())
            .spawn(move || {
                // Nothing comes when the program could not be started.
                let (carrier, group) = given.recv().map_err(io::Error::other)?;
                carrier.run(group)
            })?;
        let mut program = self.command(session.arguments())?;
        program
            .args(&self.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut group = Group::start(&mut program)?;
        let (ended, input, output) = match watch(&mut group.program) {
            Ok(watched) => watched,
            Err(error) => {
                let _ = group.end();
                return Err(error);
            }
        };
        let carried = Carrier {
            session,
            ended,
            input: Some(input),
            output: Some(output),
            unwritten,
            // A one-shot run takes nothing after its prompt.
            asked: self.prompt.is_none().then_some((woken, asked)),
            over: false,
            asking: Vec::new(),
            buffer: vec![0; 64 * 1024],
            stopped,
            events,
        };
        // The thread waits for it, and nothing else ends the thread.
        let _ = give.send((carried, group));
        let speaker = Speaker { requests, wake };
        let running = Running {
            events: told,
            stop: Some(stop),
            carrier: Some(carrier),
        };
        Ok((speaker, running))
    }
}

impl Run {
    /// The program that the run starts: the one it names, or the one of its
    /// CLI. `None` for an agent known by its protocol alone that names
    /// none.
    pub fn binary(&self) -> Option<PathBuf> {
        let installed = || self.cli.program().map(PathBuf::from);
        self.program.clone().or_else(installed)
    }

    /// The program with these arguments, in the folder, the home folder and
    /// the environment of the run, with what keeps it from updating itself.
    /// A home folder that the run names is the one where it keeps all it
    /// keeps.
    fn command(
        &self,
        arguments: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) -> io::Result<Command> {
        let needs = self.cli.needs();
        let binary = self.binary().ok_or_else(|| {
            io::Error::other("an agent known by its protocol alone needs its program")
        })?;
        let mut program = Command::new(binary);
        program
            .args(arguments)
            .envs(needs.no_update.iter().copied())
            .envs(&self.env);
        if let Some(home) = &self.home {
            for variable in needs.elsewhere {
                program.env_remove(variable);
            }
            program.env("HOME", home);
        }
        if let Some(cwd) = &self.cwd {
            program.current_dir(cwd);
        }
        Ok(program)
    }

    /// Opens the CLI's own screen in the terminal of the caller, for the
    /// conversation of the run, and waits for the person to leave it. The
    /// program has the terminal, and stays in the group of the caller that
    /// the terminal serves: what it starts there is the person's. Its
    /// prompt does not count.
    pub fn terminal(&self) -> io::Result<ExitStatus> {
        let arguments = self
            .cli
            .screen(&self.conversation)
            .map_err(io::Error::other)?;
        let mut program = self.command(arguments)?;
        program.args(&self.arguments).status()
    }

    /// Starts an errand on the account of the home folder of the run, with
    /// its program, its folder and its environment. Its conversation, its
    /// prompt and the arguments of the CLI's own do not count. What the
    /// program writes on its standard error is read with what it writes on
    /// its standard output.
    pub fn errand(&self, operation: Operation) -> io::Result<Doing> {
        let Some(errand) = Errand::new(self.cli, operation) else {
            let none = "has no errand on an account that the library knows of";
            return Err(io::Error::other(format!("{:?} {none}", self.cli)));
        };
        let (mut output, written) = pipe()?;
        let mut program = self.command(errand.arguments())?;
        program
            .stdin(Stdio::piped())
            .stdout(written.try_clone()?)
            .stderr(written);
        let mut group = Group::start(&mut program)?;
        // The command holds ends of the pipe, which would keep it open.
        drop(program);
        let watched = pidfd_open(Pid::from_child(&group.program), PidfdFlags::empty());
        let ended = match watched.map_err(io::Error::from).and_then(|ended| {
            never_wait(&output)?;
            Ok(ended)
        }) {
            Ok(ended) => ended,
            Err(error) => {
                let _ = group.end();
                return Err(error);
            }
        };
        let input = group.program.stdin.take();
        let shared = Arc::new(Mutex::new(Errands { errand, input }));
        let opening = lock(&shared).errand.opening();
        lock(&shared).write(&opening);
        let (told, links) = mpsc::channel();
        let reading = Arc::clone(&shared);
        let reader = thread::Builder::new()
            .name("agent errand".into())
            .spawn(move || {
                let mut bytes = vec![0; 64 * 1024];
                let mut told = Some(told);
                // Reads what the program wrote until there is nothing more
                // for now, and says whether more may come.
                let mut take = |output: &mut PipeReader| loop {
                    let length = match output.read(&mut bytes) {
                        Ok(length @ 1..) => length,
                        Err(error) if not_now(&error) => return true,
                        Ok(0) | Err(_) => return false,
                    };
                    let mut shared = lock(&reading);
                    shared.errand.read(&bytes[..length]);
                    shared.write(&[]);
                    if let Some(link) = shared.errand.link().filter(|_| told.is_some()) {
                        let _ = told.take().map(|told| told.send(link.clone()));
                    }
                };
                // Until the program ends, and what it wrote before is read:
                // a process it left behind may hold the pipe open, and is
                // not waited for.
                loop {
                    let mut watch = [
                        PollFd::new(&output, PollFlags::IN),
                        PollFd::new(&ended, PollFlags::IN),
                    ];
                    match poll(&mut watch, None) {
                        Err(Errno::INTR) => continue,
                        Err(_) => return,
                        Ok(_) => {}
                    }
                    let over = !watch[1].revents().is_empty();
                    if !take(&mut output) || over {
                        return;
                    }
                }
            });
        let reader = match reader {
            Ok(reader) => reader,
            Err(error) => {
                let _ = group.end();
                return Err(error);
            }
        };
        Ok(Doing {
            shared,
            links,
            group: Some(group),
            reader: Some(reader),
        })
    }
}

/// An errand on the account of a home folder that has started.
///
/// It leaves nothing behind, as a [`Running`] does: dropping it kills the
/// program and what it started, and returns once that is done.
#[derive(Debug)]
pub struct Doing {
    shared: Arc<Mutex<Errands>>,
    /// Where to sign in, once the program of a sign-in has said it.
    links: Receiver<Link>,
    group: Option<Group>,
    /// The thread that reads what the program writes.
    reader: Option<JoinHandle<()>>,
}

/// An errand and the input of its program, which the caller and the thread
/// that reads the program both write to.
#[derive(Debug)]
struct Errands {
    errand: Errand,
    /// The program's standard input, until nothing more goes to it.
    input: Option<ChildStdin>,
}

impl Errands {
    /// Writes bytes to the program, if it still takes any, and closes its
    /// input once the errand has nothing more to write.
    fn write(&mut self, bytes: &[u8]) {
        if let Some(input) = &mut self.input
            && input.write_all(bytes).is_err()
        {
            self.input = None;
        }
        if self.errand.done_writing() {
            self.input = None;
        }
    }
}

/// The errand, whatever became of a thread that held it.
fn lock(shared: &Mutex<Errands>) -> MutexGuard<'_, Errands> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Doing {
    /// Waits for where to sign in, which the program of a sign-in says
    /// first. It is `None` once the program has ended without saying it, as
    /// the program of another errand does.
    pub fn link(&self) -> Option<Link> {
        self.links.recv().ok()
    }

    /// Gives the program of a sign-in the code that its page gave.
    pub fn code(&self, code: &str) {
        let mut shared = lock(&self.shared);
        let bytes = shared.errand.code(code);
        shared.write(&bytes);
    }

    /// Waits for the program to end by itself, and says what came of the
    /// errand, or why it failed. Nothing of it is left then.
    pub fn ended(mut self) -> io::Result<Result<Outcome, String>> {
        let group = self
            .group
            .take()
            .ok_or_else(|| io::Error::other("the errand is over"))?;
        let ended = group.wait()?;
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        Ok(lock(&self.shared).errand.outcome(ended.success()))
    }
}

impl Drop for Doing {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            let _ = group.end();
        }
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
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
    /// Waits for the program to end by itself, and says how it ended.
    /// Nothing of the run is left then. The events that were not taken are
    /// lost.
    ///
    /// The program of a chat ends once the caller has let go of the
    /// [`Speaker`].
    pub fn ended(mut self) -> io::Result<ExitStatus> {
        let carried = self.carrier.take().map(JoinHandle::join);
        match carried {
            Some(Ok(ended)) => ended,
            _ => Err(io::Error::other("the thread that carried the run is gone")),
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

/// What tells that a program has ended, with the caller's ends of its
/// input and its output, which never wait.
fn watch(program: &mut Child) -> io::Result<(OwnedFd, ChildStdin, ChildStdout)> {
    let missing = || io::Error::other("the program has no pipe");
    let input = program.stdin.take().ok_or_else(missing)?;
    let output = program.stdout.take().ok_or_else(missing)?;
    // The program's ends stay as they are: only these never wait.
    never_wait(&input)?;
    never_wait(&output)?;
    let ended = pidfd_open(Pid::from_child(program), PidfdFlags::empty())?;
    Ok((ended, input, output))
}

/// A program in a process group of its own, which holds all that the
/// program starts and that does not leave it, with what ends that group
/// when the caller itself is gone.
#[derive(Debug)]
struct Group {
    program: Child,
    /// A shell that waits on a pipe of the caller. A word on the pipe
    /// tells it that nothing is left to end. The end of the pipe without
    /// one tells it that the caller is gone, and it kills the group.
    guard: Child,
    /// The caller's end of that pipe.
    alive: PipeWriter,
}

/// What the guard of a group runs, with the number of the group.
const GUARD: &str = "read _ && exit; kill -s KILL -- \"-$1\"";

impl Group {
    /// Starts a program in a group of its own, and the guard of that group.
    fn start(program: &mut Command) -> io::Result<Group> {
        let mut program = program.process_group(0).spawn()?;
        let guarded = pipe().and_then(|(gone, alive)| {
            // In a group of its own too: a key that interrupts the caller
            // in a terminal must not take the guard with it.
            let guard = Command::new("/bin/sh")
                .args(["-c", GUARD, "sh", &program.id().to_string()])
                .stdin(gone)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .process_group(0)
                .spawn();
            let no_guard = |error: io::Error| {
                let needed = "/bin/sh, which ends the program when its caller is gone";
                io::Error::new(error.kind(), format!("{needed}: {error}"))
            };
            Ok((guard.map_err(no_guard)?, alive))
        });
        match guarded {
            Ok((guard, alive)) => Ok(Group {
                program,
                guard,
                alive,
            }),
            Err(error) => {
                kill_group(&program);
                let _ = program.wait();
                Err(error)
            }
        }
    }

    /// Waits for the program to end by itself, then kills what is left of
    /// the group, and returns how the program ended.
    fn wait(self) -> io::Result<ExitStatus> {
        let waited =
            pidfd_open(Pid::from_child(&self.program), PidfdFlags::empty()).and_then(|ended| {
                loop {
                    match poll(&mut [PollFd::new(&ended, PollFlags::IN)], None) {
                        Err(Errno::INTR) => {}
                        waited => return waited.map(|_| ()),
                    }
                }
            });
        let ended = self.end();
        waited.map_err(io::Error::from).and(ended)
    }

    /// Kills what is left of the group, and returns how the program ended.
    fn end(mut self) -> io::Result<ExitStatus> {
        kill_group(&self.program);
        // Nothing is left for the guard to end. It is told so before the
        // program is waited for: until then, the number of the group names
        // this group and no other.
        let _ = self.alive.write_all(b"\n");
        drop(self.alive);
        let _ = self.guard.wait();
        self.program.wait()
    }
}

/// Kills every process of the group of a program that has not been waited
/// for.
fn kill_group(program: &Child) {
    let _ = kill_process_group(Pid::from_child(program), Signal::KILL);
}

/// What carries a run, on a thread of its own.
struct Carrier {
    session: Session,
    /// Readable once the program has ended.
    ended: OwnedFd,
    /// The program's standard input, until nothing more goes to it.
    input: Option<ChildStdin>,
    /// The program's standard output, until it has ended.
    output: Option<ChildStdout>,
    /// What is still to be written to the program.
    unwritten: Vec<u8>,
    /// What the caller of a chat asks for, with what tells that it asked,
    /// until the caller has ended the chat.
    asked: Option<(PipeReader, Receiver<Request>)>,
    /// Whether the caller has ended the chat.
    over: bool,
    /// The requests for a permission that the caller was told of and has
    /// not answered, by their ids.
    asking: Vec<String>,
    /// Reusable buffer for reading the program's output.
    buffer: Vec<u8>,
    /// It ends when the caller lets go of the run.
    stopped: PipeReader,
    events: Sender<Event>,
}

/// What can go on without waiting.
#[derive(Default)]
struct Ready {
    stopped: bool,
    ended: bool,
    asked: bool,
    input: bool,
    output: bool,
}

impl Carrier {
    /// Carries the run until the program ends or the caller lets go of it,
    /// ends what is left of it, and returns how the program ended.
    fn run(mut self, group: Group) -> io::Result<ExitStatus> {
        self.carry();
        group.end()
    }

    /// Carries the run until the program ends or the caller lets go of it.
    fn carry(&mut self) {
        loop {
            // A chat that the caller has ended goes on for as long as it
            // has work: a program whose input closes may drop a turn that
            // runs, or never get a message that the session still holds.
            let ended = self.over && !self.session.busy();
            if self.unwritten.is_empty() && (ended || self.session.done_writing()) {
                self.input = None;
            }
            let ready = self.wait();
            if ready.stopped {
                return;
            }
            if ready.asked {
                self.hear();
            }
            if ready.input {
                self.write();
            }
            if ready.output {
                self.read();
            }
            if ready.ended {
                // What it wrote before it ended is still to be read. A
                // process it left behind may hold the stream open, and is
                // not waited for.
                while self.read() {}
                return;
            }
        }
    }

    /// Waits until something can go on, and says what.
    fn wait(&self) -> Ready {
        loop {
            let asked = self.asked.as_ref().map(|(woken, _)| woken.as_fd());
            let writing = self.input.as_ref().filter(|_| !self.unwritten.is_empty());
            let streams = [
                (asked, PollFlags::IN),
                (writing.map(AsFd::as_fd), PollFlags::OUT),
                (self.output.as_ref().map(AsFd::as_fd), PollFlags::IN),
            ];
            let mut watch = vec![
                PollFd::new(&self.stopped, PollFlags::IN),
                PollFd::new(&self.ended, PollFlags::IN),
            ];
            // Where each stream that is open is watched.
            let mut places = [None; 3];
            for (place, (stream, flags)) in places.iter_mut().zip(streams) {
                if let Some(stream) = stream {
                    *place = Some(watch.len());
                    watch.push(PollFd::from_borrowed_fd(stream, flags));
                }
            }
            match poll(&mut watch, None) {
                Err(Errno::INTR) => {}
                Ok(_) => {
                    // A stream that closed or broke is ready too: reading
                    // or writing it then says so.
                    let ready =
                        |at: Option<usize>| at.is_some_and(|at| !watch[at].revents().is_empty());
                    return Ready {
                        stopped: ready(Some(0)),
                        ended: ready(Some(1)),
                        asked: ready(places[0]),
                        input: ready(places[1]),
                        output: ready(places[2]),
                    };
                }
                // Nothing here can be watched any more.
                Err(_) => {
                    return Ready {
                        stopped: true,
                        ..Ready::default()
                    };
                }
            }
        }
    }

    /// Takes what the caller asked for since the last time, and notes
    /// whether the caller has ended the chat.
    fn hear(&mut self) {
        let Some((mut woken, asked)) = self.asked.take() else {
            return;
        };
        let over = loop {
            match woken.read(&mut [0; 64]) {
                Ok(0) => break true,
                Ok(_) => {}
                Err(error) if not_now(&error) => break false,
                Err(_) => break true,
            }
        };
        // The caller asks before it tells, and lets go of what it asks
        // through before it stops telling: nothing it asked for is missed.
        for request in asked.try_iter() {
            let bytes = match request {
                Request::Message(text) => self.session.message(&text),
                Request::Answer { request, decision } => {
                    self.asking.retain(|waiting| *waiting != request);
                    self.session.answer(&request, decision)
                }
                Request::Interrupt => self.session.interrupt(),
            };
            self.give(bytes);
        }
        if over {
            self.over = true;
            // Nobody is left to answer what the agent has asked for.
            for request in std::mem::take(&mut self.asking) {
                let denial = self.session.answer(&request, Decision::Deny);
                self.give(denial);
            }
        } else {
            self.asked = Some((woken, asked));
        }
    }

    /// Writes what the program takes now of what is to be written.
    fn write(&mut self) {
        let Some(input) = &mut self.input else { return };
        match input.write(&self.unwritten) {
            Ok(written) => {
                self.unwritten.drain(..written);
            }
            Err(error) if not_now(&error) => {}
            // The program reads no more.
            Err(_) => {
                self.input = None;
                self.unwritten.clear();
            }
        }
    }

    /// Reads what the program wrote, and tells what it stands for. Returns
    /// whether there may be more right now.
    fn read(&mut self) -> bool {
        let Some(output) = &mut self.output else {
            return false;
        };
        let length = match output.read(&mut self.buffer) {
            Ok(length @ 1..) => length,
            Err(error) if not_now(&error) => return false,
            Ok(0) | Err(_) => {
                self.output = None;
                return false;
            }
        };
        let reading = self.session.read(&self.buffer[..length]);
        self.give(reading.reply);
        for event in reading.events {
            match &event {
                Event::Permission { id, .. } if self.over => {
                    // Nobody is left to answer.
                    let denial = self.session.answer(id, Decision::Deny);
                    self.give(denial);
                    continue;
                }
                Event::Permission { id, .. } => self.asking.push(id.clone()),
                Event::Ended(_) => self.asking.clear(),
                _ => {}
            }
            // A caller that listens no more has let go of the run, or is
            // about to.
            let _ = self.events.send(event);
        }
        true
    }

    /// Adds bytes to what is to be written to the program, if it still
    /// takes any.
    fn give(&mut self, bytes: Vec<u8>) {
        if self.input.is_some() {
            self.unwritten.extend(bytes);
        }
    }
}

/// Whether reading or writing would have had to wait, or was interrupted.
fn not_now(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}

/// Makes reading and writing this end of a pipe never wait.
fn never_wait(end: impl AsFd) -> io::Result<()> {
    let flags = fcntl_getfl(&end)?;
    Ok(fcntl_setfl(&end, flags | OFlags::NONBLOCK)?)
}
