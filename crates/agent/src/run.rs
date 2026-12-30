//! A run of the program of a CLI: starts it, carries bytes between it and
//! the session or the errand that speaks to it, and tells the caller what
//! it says.
//!
//! Nothing here waits on one side while the other has something to say: a
//! program that writes before it reads, or that never reads, holds nothing
//! up.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;
use std::{env, fs, io};

use serde_json::{Value, json};

use crate::account::{API_KEY_WARNING, AuthMode, CliStatus, plain};
use crate::json::text;
use crate::os;
use crate::sessions::{
    self, SessionFiles, SessionInfo, Transcript, parse_antigravity_list, parse_antigravity_load,
    parse_codex_list, parse_codex_transcript, validate_session_id,
};
use crate::{
    Cli, Conversation, Decision, Errand, Error, Event, Link, Message, Mode, ModelInfo, Models,
    Operation, Outcome, Session,
};

/// A run of the program of a CLI.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct Run {
    /// The coding agent CLI to run.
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
    /// Conversation settings passed when opening the session or screen.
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
    Answer {
        /// Identifier from the matching [`Event::Permission`].
        request: String,
        /// Caller's permission decision.
        decision: Decision,
    },
    /// The reply to questions that an [`Event::Question`] carried, with the
    /// id it had. `answers` maps each question's id to its chosen option(s)
    /// or free-form text; `None` declines the question.
    Reply {
        /// Identifier from the matching [`Event::Question`].
        request: String,
        /// Answers keyed by question id, or `None` to decline.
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
    /// Temporary prompt file owned for the lifetime of the child process.
    _prompt_file: Option<TempFile>,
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
        let (conversation, prompt_file) = self.spill_claude_instructions()?;
        let mut session = Session::new(self.cli, mode, &conversation, &folder);
        if !session.files().is_empty() {
            let Some(home) = &self.home else {
                return Err(Error::MissingHome { cli: self.cli });
            };
            for (path, content) in session.files() {
                write_atomic(&home.join(path), content)?;
            }
        }
        let (requests, asked) = mpsc::channel();
        let (events, told) = mpsc::channel();

        let mut unwritten = session.opening();
        if let Some(prompt) = &self.prompt {
            unwritten.extend(session.message(prompt));
        }
        let mut program = self.command(session.arguments());
        if let Some(file) = &prompt_file {
            program.arg(format!(
                "--append-system-prompt-file={}",
                file.path.display()
            ));
        }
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
            _prompt_file: prompt_file,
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
        let (conversation, _prompt_file) = self.spill_claude_instructions()?;
        let arguments = self.cli.screen(&conversation)?;
        let mut program = self.command(arguments);
        if let Some(file) = &_prompt_file {
            program.arg(format!(
                "--append-system-prompt-file={}",
                file.path.display()
            ));
        }
        Ok(program.args(&self.arguments).status()?)
    }

    /// For Claude Code with large `instructions`, spills the prompt to a
    /// private temporary file passed via `--append-system-prompt-file` so the
    /// spawn stays well below Linux's 128 KiB `MAX_ARG_STRLEN` limit.
    fn spill_claude_instructions(&self) -> io::Result<(Cow<'_, Conversation>, Option<TempFile>)> {
        if self.cli == Cli::ClaudeCode
            && let Some(instructions) = &self.conversation.instructions
            && instructions.len() > crate::claude::INLINE_INSTRUCTIONS_LIMIT
        {
            let file = TempFile::write("agent-instructions", instructions.as_bytes())?;
            let mut trimmed = self.conversation.clone();
            trimmed.instructions = None;
            return Ok((Cow::Owned(trimmed), Some(file)));
        }
        Ok((Cow::Borrowed(&self.conversation), None))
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
        let api_key = (operation == Operation::Read)
            .then(|| self.active_api_key())
            .flatten();
        Ok(Doing {
            handle,
            links,
            api_key,
        })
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
    /// `HOME`.
    pub(crate) fn effective_home(&self) -> Option<PathBuf> {
        self.home
            .clone()
            .or_else(|| env::var_os("HOME").map(PathBuf::from))
    }

    /// Name of the first active (non-empty) API-key environment variable for
    /// this CLI in the run's effective environment, if any.
    fn active_api_key(&self) -> Option<String> {
        for &var in self.cli.needs().api_key_env {
            let active = match self.env.get(var) {
                Some(val) => !val.is_empty(),
                None => env::var_os(var).is_some_and(|val| !val.is_empty()),
            };
            if active {
                return Some(var.to_owned());
            }
        }
        None
    }

    /// Detects the active authentication mode without reading any secret
    /// values: checks API-key environment variables (which override
    /// subscriptions in each CLI), then the subscription login file on disk.
    fn detect_auth(&self) -> AuthMode {
        if let Some(var) = self.active_api_key() {
            return AuthMode::ApiKey {
                source: Some(var),
                warning: API_KEY_WARNING.to_owned(),
            };
        }
        if let Some(home) = self.effective_home()
            && home.join(self.cli.needs().login).exists()
        {
            return AuthMode::Subscription;
        }
        AuthMode::SignedOut
    }

    /// Lists saved sessions for this CLI and home folder.
    pub fn sessions(&self) -> Result<Vec<SessionInfo>, Error> {
        match self.cli {
            Cli::ClaudeCode => sessions::claude_list(&self.require_home()?),
            Cli::Codex => {
                let mut all = Vec::new();
                let mut seen_ids = HashSet::new();
                let mut seen_cursors = HashSet::new();
                let mut cursor: Option<String> = None;
                loop {
                    let mut params = json!({"limit": 100});
                    if let Some(c) = &cursor {
                        params["cursor"] = json!(c);
                    }
                    let opening =
                        codex_rpc(json!({"id": 1, "method": "thread/list", "params": params}));
                    let (response, _) = self.run_rpc(&["app-server"], &opening, 1)?;
                    for info in parse_codex_list(&response)? {
                        if seen_ids.insert(info.id.clone()) {
                            all.push(info);
                        }
                    }
                    let next = response["result"]["nextCursor"]
                        .as_str()
                        .filter(|c| !c.is_empty())
                        .map(str::to_owned);
                    match next {
                        Some(next_cursor) if seen_cursors.insert(next_cursor.clone()) => {
                            cursor = Some(next_cursor);
                        }
                        _ => break,
                    }
                }
                Ok(all)
            }
            Cli::Antigravity => {
                let opening = acp_rpc("session/list", json!({}));
                let (response, _) = self.run_rpc(&["acp"], &opening, 1)?;
                let mut list = parse_antigravity_list(&response)?;
                if let Some(home) = self.effective_home() {
                    for item in &mut list {
                        if let Ok(files) =
                            sessions::session_files(Cli::Antigravity, &home, &item.id)
                            && !files.paths.is_empty()
                        {
                            item.size_bytes = Some(files.size_bytes);
                        }
                    }
                }
                Ok(list)
            }
        }
    }

    /// Reads the saved conversation history of session `id` as a unified
    /// [`Transcript`].
    pub fn session_read(&self, id: &str) -> Result<Transcript, Error> {
        validate_session_id(id)?;
        match self.cli {
            Cli::ClaudeCode => sessions::claude_read(&self.require_home()?, id),
            Cli::Codex => {
                let opening = codex_rpc(json!({
                    "id": 1,
                    "method": "thread/read",
                    "params": {"threadId": id, "includeTurns": true},
                }));
                let (response, _) = self.run_rpc(&["app-server"], &opening, 1)?;
                parse_codex_transcript(&response)
            }
            Cli::Antigravity => {
                let opening = acp_rpc("session/load", json!({"sessionId": id, "mcpServers": []}));
                let (response, notifications) = self.run_rpc(&["acp"], &opening, 1)?;
                if let Some(error) = response.get("error") {
                    let msg = text(error, "message");
                    return Err(Error::ErrandFailed(if msg.is_empty() {
                        error.to_string()
                    } else {
                        msg.to_owned()
                    }));
                }
                let size_bytes = self
                    .effective_home()
                    .and_then(|home| sessions::session_files(Cli::Antigravity, &home, id).ok())
                    .filter(|f| !f.paths.is_empty())
                    .map(|f| f.size_bytes);
                let info = SessionInfo {
                    id: id.to_owned(),
                    title: None,
                    cwd: None,
                    created_at: None,
                    updated_at: None,
                    size_bytes,
                };
                Ok(parse_antigravity_load(id, &notifications, Some(info)))
            }
        }
    }

    /// Forks saved session `id` into a new session and returns the new
    /// session's id.
    pub fn session_fork(&self, id: &str) -> Result<String, Error> {
        validate_session_id(id)?;
        match self.cli {
            Cli::ClaudeCode => sessions::claude_fork(&self.require_home()?, id),
            Cli::Codex => {
                let opening = codex_rpc(json!({
                    "id": 1,
                    "method": "thread/fork",
                    "params": {"threadId": id, "excludeTurns": true},
                }));
                let (response, _) = self.run_rpc(&["app-server"], &opening, 1)?;
                if let Some(error) = response.get("error") {
                    let msg = text(error, "message");
                    return Err(Error::ErrandFailed(if msg.is_empty() {
                        error.to_string()
                    } else {
                        msg.to_owned()
                    }));
                }
                let new_id = text(&response["result"]["thread"], "id");
                if new_id.is_empty() {
                    return Err(Error::ErrandFailed(
                        "Codex thread/fork returned no id".into(),
                    ));
                }
                Ok(new_id.to_owned())
            }
            Cli::Antigravity => {
                let opening = acp_rpc("session/fork", json!({"sessionId": id, "mcpServers": []}));
                let (response, _) = self.run_rpc(&["acp"], &opening, 1)?;
                if let Some(error) = response.get("error") {
                    let msg = text(error, "message");
                    return Err(Error::ErrandFailed(if msg.is_empty() {
                        error.to_string()
                    } else {
                        msg.to_owned()
                    }));
                }
                let new_id = text(&response["result"], "sessionId");
                if new_id.is_empty() {
                    return Err(Error::ErrandFailed(
                        "Antigravity session/fork returned no sessionId".into(),
                    ));
                }
                Ok(new_id.to_owned())
            }
        }
    }

    /// Deletes saved session `id` cleanly and returns the on-disk files that
    /// belonged to it.
    pub fn session_delete(&self, id: &str) -> Result<SessionFiles, Error> {
        validate_session_id(id)?;
        match self.cli {
            Cli::ClaudeCode => sessions::claude_delete(&self.require_home()?, id),
            Cli::Codex => {
                let files = self
                    .effective_home()
                    .and_then(|home| sessions::session_files(Cli::Codex, &home, id).ok())
                    .unwrap_or_else(|| SessionFiles {
                        id: id.to_owned(),
                        paths: Vec::new(),
                        size_bytes: 0,
                    });
                let mut output = Vec::new();
                let succeeded = os::run_short(
                    self.command(["delete", "--force", id]),
                    Vec::new(),
                    true,
                    |bytes| {
                        output.extend_from_slice(bytes);
                        true
                    },
                )?;
                if !succeeded {
                    return Err(Error::ErrandFailed(last_line(&output)));
                }
                Ok(files)
            }
            Cli::Antigravity => {
                let files = self
                    .effective_home()
                    .and_then(|home| sessions::session_files(Cli::Antigravity, &home, id).ok())
                    .unwrap_or_else(|| SessionFiles {
                        id: id.to_owned(),
                        paths: Vec::new(),
                        size_bytes: 0,
                    });
                let mut output = Vec::new();
                let succeeded = os::run_short(
                    self.command(["conversations", "clean", "--yes", id]),
                    Vec::new(),
                    true,
                    |bytes| {
                        output.extend_from_slice(bytes);
                        true
                    },
                )?;
                if !succeeded {
                    return Err(Error::ErrandFailed(last_line(&output)));
                }
                Ok(files)
            }
        }
    }

    /// Inspects the exact on-disk files and directories owned by session `id`
    /// inside this run's home folder.
    pub fn session_files(&self, id: &str) -> Result<SessionFiles, Error> {
        sessions::session_files(self.cli, &self.require_home()?, id)
    }

    fn require_home(&self) -> Result<PathBuf, Error> {
        self.effective_home()
            .ok_or(Error::MissingHome { cli: self.cli })
    }

    /// Runs a short-lived JSON-RPC exchange against the CLI, collecting
    /// notifications until the response for `target_id` arrives.
    fn run_rpc(
        &self,
        args: &[&str],
        opening: &[Value],
        target_id: u64,
    ) -> Result<(Value, Vec<Value>), Error> {
        let mut unread = Vec::new();
        let mut notifications = Vec::new();
        let mut answer: Option<Value> = None;
        let mut plain_lines = Vec::new();
        let bytes_in = crate::lines(opening);
        let _ = os::run_short(self.command(args), bytes_in, false, |chunk| {
            let mut searched = unread.len();
            unread.extend_from_slice(chunk);
            let mut start = 0;
            while let Some(offset) = unread[searched..].iter().position(|b| *b == b'\n') {
                let end = searched + offset;
                let text = String::from_utf8_lossy(&unread[start..end]);
                if let Ok(msg) = serde_json::from_str::<Value>(&text) {
                    if msg["id"].as_u64() == Some(target_id) && msg.get("method").is_none() {
                        answer = Some(msg);
                    } else if msg.get("method").is_some() && msg.get("id").is_none() {
                        notifications.push(msg);
                    }
                } else {
                    plain_lines.push(plain(text.trim_end_matches('\r')));
                }
                start = end + 1;
                searched = start;
            }
            unread.drain(..start);
            answer.is_some()
        })?;
        if answer.is_none() && !unread.is_empty() {
            let tail = String::from_utf8_lossy(&unread);
            if let Ok(msg) = serde_json::from_str::<Value>(&tail) {
                if msg["id"].as_u64() == Some(target_id) && msg.get("method").is_none() {
                    answer = Some(msg);
                }
            } else {
                plain_lines.push(plain(tail.trim_end_matches('\r')));
            }
        }
        match answer {
            Some(response) => Ok((response, notifications)),
            None => {
                let reason = plain_lines
                    .iter()
                    .rev()
                    .map(|l| l.trim())
                    .find(|l| !l.is_empty())
                    .unwrap_or("the program ended without answering")
                    .to_owned();
                Err(Error::ErrandFailed(reason))
            }
        }
    }
}

fn codex_rpc(request: Value) -> Vec<Value> {
    let client = json!({"name": env!("CARGO_CRATE_NAME"), "version": env!("CARGO_PKG_VERSION")});
    vec![
        json!({"id": 0, "method": "initialize", "params": {"clientInfo": client}}),
        json!({"method": "initialized"}),
        request,
    ]
}

fn acp_rpc(method: &str, params: Value) -> Vec<Value> {
    let client = json!({"name": env!("CARGO_CRATE_NAME"), "version": env!("CARGO_PKG_VERSION")});
    vec![
        json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": client},
        }),
        json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}),
    ]
}

/// A private temporary file removed automatically when dropped.
#[derive(Debug)]
struct TempFile {
    path: PathBuf,
}

impl TempFile {
    fn write(prefix: &str, content: &[u8]) -> io::Result<Self> {
        let dir = env::temp_dir();
        let pid = std::process::id();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("{prefix}-{pid}-{seq}.txt"));
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(mut file) => {
                    if let Err(error) = file.write_all(content).and_then(|()| file.flush()) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(error);
                    }
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Writes `content` to `path` atomically by creating a unique temporary file
/// in the same directory and renaming it into place. Skips rewriting when
/// `path` already holds identical bytes.
fn write_atomic(path: &Path, content: &[u8]) -> io::Result<()> {
    if let Ok(existing) = fs::read(path)
        && existing == content
    {
        return Ok(());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let pid = std::process::id();
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".{name}.tmp.{pid}.{seq}"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(mut file) => {
                let written = file.write_all(content).and_then(|()| file.flush());
                drop(file);
                if let Err(error) = written {
                    let _ = fs::remove_file(&tmp);
                    return Err(error);
                }
                if let Err(error) = fs::rename(&tmp, path) {
                    let _ = fs::remove_file(&tmp);
                    return Err(error);
                }
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

fn last_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .rev()
        .map(|l| plain(l.trim_end_matches('\r')))
        .map(|l| l.trim().to_owned())
        .find(|l| !l.is_empty())
        .unwrap_or_else(|| "the command failed without saying why".to_owned())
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
    /// Active API-key env var for `Operation::Read`, used to report
    /// [`Outcome::ApiKey`] when the CLI has no subscription plan limits.
    api_key: Option<String>,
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
        let outcome = self.handle.ended()?;
        if outcome == Outcome::SignedOut
            && let Some(source) = self.api_key.take()
        {
            return Ok(Outcome::ApiKey {
                source: Some(source),
                warning: API_KEY_WARNING.to_owned(),
            });
        }
        Ok(outcome)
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
