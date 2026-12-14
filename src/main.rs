//! The `agent` command: runs the program of a CLI from config files (TOML or
//! JSON), environment variables, and CLI arguments via `clic`, and prints what
//! the agent says, one event on each line. In a chat, it reads what to ask of
//! the agent on its input, one request on each line. Or it opens the CLI's own
//! screen, or does an errand on the account of its home folder.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::{self, BufRead, Write};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{ExitCode, ExitStatus};
use std::thread;

use agent::{
    Cli as AgentCli, Conversation, Covers, Error as AgentError, Link, McpServer, Operation,
    Permissions as AgentPermissions, Request, Rule as AgentRule, Ruling as AgentRuling, Run,
    Speaker, Stream as AgentStream, Usage,
};
use clic::tree::{Entry, Node, Scalar};
use clic::value::{ReadCtx, TypeSpec, Value};
use clic::{Clic, ErrorKind, Path as ClicPath, Written, exit};

/// Speak to the CLI of a coding agent through one interface.
#[derive(Debug, Clic)]
#[clic(
    name = "agent",
    version,
    overrides = "both",
    remap("conversation.resume" => "resume", short = 'r'),
    remap("conversation.fork" => "fork-session"),
    remap("conversation.instructions" => "instructions"),
    remap("conversation.model" => "model", short = 'm'),
    remap("conversation.effort" => "effort", short = 'e'),
    remap("conversation.stream" => "stream"),
    remap("conversation.mcp_servers" => "mcp-servers"),
    remap("conversation.output_schema" => "output-schema"),
    remap("conversation.permissions" => "permissions"),
    remap("conversation.used" => "used"),
)]
struct CliArgs {
    /// The coding agent CLI to speak to.
    cli: Cli,
    /// Program name on PATH or path to the CLI binary.
    program: Option<Written>,
    /// Arguments of the CLI's own, after the ones of the library.
    #[clic(default)]
    arguments: Vec<String>,
    /// Variables to add or override in the program's environment.
    #[clic(default)]
    env: BTreeMap<String, String>,
    /// Folder the program starts in, where the conversation takes place.
    cwd: Option<ClicPath>,
    /// Home folder where the CLI keeps its login and settings.
    home: Option<ClicPath>,
    /// One prompt for a one-shot run; omit to run a JSON chat.
    #[clic(short = 'p')]
    prompt: Option<String>,
    /// Conversation settings.
    #[clic(default)]
    conversation: ConversationArgs,
    /// Command to perform.
    #[clic(subcommand)]
    command: Subcommand,
}

#[derive(Debug, Clic)]
enum Subcommand {
    /// Run a one-shot prompt or an interactive JSON chat.
    Run,
    /// Open the CLI's own terminal screen for the conversation.
    Terminal,
    /// Check CLI installation, version, and authentication mode.
    Status,
    /// List available models and supported reasoning effort levels.
    Models,
    /// Manage saved sessions (list, read, fork, delete, files).
    Sessions {
        #[clic(subcommand)]
        action: SessionCommand,
    },
    /// Sign in the account of the home folder.
    SignIn,
    /// Read account sign-in status and plan limits.
    Account,
    /// Sign out the account of the home folder.
    SignOut,
}

#[derive(Debug, Clic)]
enum SessionCommand {
    /// List saved sessions in the home folder.
    List,
    /// Read a saved session's transcript as unified turns.
    Read {
        /// Id of the saved session.
        id: String,
    },
    /// Fork a saved session into a new session id.
    Fork {
        /// Id of the saved session to fork.
        id: String,
    },
    /// Delete a saved session and its on-disk files.
    Delete {
        /// Id of the saved session to delete.
        id: String,
    },
    /// List the exact on-disk files and byte size of a saved session.
    Files {
        /// Id of the saved session.
        id: String,
    },
}

#[derive(Debug, Clone, Copy, Clic)]
enum Cli {
    ClaudeCode,
    Codex,
    Antigravity,
}

impl From<Cli> for AgentCli {
    fn from(cli: Cli) -> AgentCli {
        match cli {
            Cli::ClaudeCode => AgentCli::ClaudeCode,
            Cli::Codex => AgentCli::Codex,
            Cli::Antigravity => AgentCli::Antigravity,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Clic)]
enum Stream {
    #[default]
    Blocks,
    Deltas,
    Both,
}

impl From<Stream> for AgentStream {
    fn from(stream: Stream) -> AgentStream {
        match stream {
            Stream::Blocks => AgentStream::Blocks,
            Stream::Deltas => AgentStream::Deltas,
            Stream::Both => AgentStream::Both,
        }
    }
}

#[derive(Debug, Default, Clic)]
struct ConversationArgs {
    /// Id of an earlier conversation to resume.
    resume: Option<String>,
    /// Fork the resumed conversation into a new conversation id.
    #[clic(default)]
    fork: bool,
    /// Additional instructions for the agent.
    instructions: Option<String>,
    /// Model name as known by the CLI.
    model: Option<String>,
    /// Reasoning effort level as known by the CLI.
    effort: Option<String>,
    /// How text and reasoning are delivered (`blocks`, `deltas`, or `both`).
    #[clic(default)]
    stream: Stream,
    /// Named MCP servers attached to the conversation.
    #[clic(default)]
    mcp_servers: BTreeMap<String, McpServerArg>,
    /// Optional JSON Schema constraining the agent's final response.
    output_schema: Option<JsonValueArg>,
    /// What the agent may do without asking (`"everything"`, or a table of `rules`, `search` and `subagents`).
    #[clic(default)]
    permissions: PermissionsArg,
    /// Tokens already used by a resumed conversation.
    #[clic(default)]
    used: UsageArgs,
}

#[derive(Debug)]
struct McpServerArg(McpServer);

#[derive(Debug, Clone, Copy, Clic)]
enum McpTransport {
    Stdio,
    Http,
}

#[derive(Debug, Clic)]
struct McpServerKeysArg {
    /// Transport (`stdio` or `http`).
    transport: McpTransport,
    /// Executable for a `stdio` server.
    command: Option<String>,
    /// Arguments passed to a `stdio` server.
    #[clic(default)]
    args: Vec<String>,
    /// Environment variables passed to a `stdio` server.
    #[clic(default)]
    env: BTreeMap<String, String>,
    /// Endpoint URL for an `http` server.
    url: Option<String>,
    /// HTTP headers sent to an `http` server.
    #[clic(default)]
    headers: BTreeMap<String, String>,
}

impl Value for McpServerArg {
    const TYPE_SPEC: TypeSpec = <McpServerKeysArg as Value>::TYPE_SPEC;

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let keys = <McpServerKeysArg as Value>::read(entry, ctx)?;
        match keys.transport {
            McpTransport::Stdio => {
                let mut ok = true;
                if keys.url.is_some() {
                    ctx.error(entry, ErrorKind::Validation, "`url` is for `http` servers");
                    ok = false;
                }
                if !keys.headers.is_empty() {
                    ctx.error(
                        entry,
                        ErrorKind::Validation,
                        "`headers` is for `http` servers",
                    );
                    ok = false;
                }
                let Some(command) = keys.command.filter(|c| !c.is_empty()) else {
                    ctx.error(
                        entry,
                        ErrorKind::Validation,
                        "`command` is required for `stdio` servers",
                    );
                    return None;
                };
                ok.then_some(Self(McpServer::Stdio {
                    command,
                    args: keys.args,
                    env: keys.env,
                }))
            }
            McpTransport::Http => {
                let mut ok = true;
                if keys.command.is_some() {
                    ctx.error(
                        entry,
                        ErrorKind::Validation,
                        "`command` is for `stdio` servers",
                    );
                    ok = false;
                }
                if !keys.args.is_empty() {
                    ctx.error(
                        entry,
                        ErrorKind::Validation,
                        "`args` is for `stdio` servers",
                    );
                    ok = false;
                }
                if !keys.env.is_empty() {
                    ctx.error(entry, ErrorKind::Validation, "`env` is for `stdio` servers");
                    ok = false;
                }
                let Some(url) = keys.url.filter(|u| !u.is_empty()) else {
                    ctx.error(
                        entry,
                        ErrorKind::Validation,
                        "`url` is required for `http` servers",
                    );
                    return None;
                };
                ok.then_some(Self(McpServer::Http {
                    url,
                    headers: keys.headers,
                }))
            }
        }
    }
}

#[derive(Debug)]
struct JsonValueArg(serde_json::Value);

impl Value for JsonValueArg {
    const TYPE_SPEC: TypeSpec = TypeSpec::Custom("JSON");

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        entry_to_json(entry, ctx).map(Self)
    }
}

fn entry_to_json(entry: &Entry, ctx: &mut ReadCtx) -> Option<serde_json::Value> {
    match &entry.node {
        Node::Table(table) => {
            let mut map = serde_json::Map::new();
            for (key, value) in table {
                map.insert(key.clone(), entry_to_json(value, ctx)?);
            }
            Some(serde_json::Value::Object(map))
        }
        Node::List(items) => {
            let mut list = Vec::with_capacity(items.len());
            for item in items {
                list.push(entry_to_json(item, ctx)?);
            }
            Some(serde_json::Value::Array(list))
        }
        Node::Scalar(scalar) => match scalar {
            Scalar::String(s) => Some(serde_json::Value::String(s.clone())),
            Scalar::OsString(s) => {
                Some(serde_json::Value::String(s.to_string_lossy().into_owned()))
            }
            Scalar::Int(n) => i64::try_from(*n).ok().map(serde_json::Value::from),
            Scalar::Uint(n) => u64::try_from(*n).ok().map(serde_json::Value::from),
            Scalar::Float(f) => serde_json::Number::from_f64(*f).map(serde_json::Value::Number),
            Scalar::Bool(b) => Some(serde_json::Value::Bool(*b)),
            Scalar::Null => Some(serde_json::Value::Null),
            _ => {
                ctx.error(entry, ErrorKind::Deserialize, "unsupported scalar value");
                None
            }
        },
        Node::Typed { value, .. } => match serde_json::from_str::<serde_json::Value>(value) {
            Ok(parsed) => Some(parsed),
            Err(error) => {
                ctx.error(entry, ErrorKind::Syntax, format!("invalid JSON: {error}"));
                None
            }
        },
        _ => {
            ctx.error(entry, ErrorKind::Deserialize, "unsupported value");
            None
        }
    }
}

#[derive(Debug, Default, Clic)]
struct UsageArgs {
    #[clic(default)]
    input: u64,
    #[clic(default)]
    cached: u64,
    #[clic(default)]
    stored: u64,
    #[clic(default)]
    output: u64,
}

#[derive(Debug, Default)]
struct PermissionsArg(AgentPermissions);

#[derive(Debug, Default, Clic)]
struct RestrictedPermissionsArg {
    /// Named permission rules merged across layers.
    #[clic(default)]
    rules: BTreeMap<String, RuleArg>,
    /// Whether the agent may search the web.
    #[clic(default)]
    search: bool,
    /// Whether the agent may spawn or manage subagents.
    #[clic(default)]
    subagents: bool,
}

impl Value for PermissionsArg {
    const TYPE_SPEC: TypeSpec = <RestrictedPermissionsArg as Value>::TYPE_SPEC;
    const HAS_IMPLICIT_DEFAULT: bool = true;

    fn implicit_default() -> Option<Self> {
        Some(Self(AgentPermissions::default()))
    }

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        match &entry.node {
            Node::Scalar(Scalar::String(word)) | Node::Typed { value: word, .. } => {
                if let Node::Typed {
                    value,
                    parse_error: Some(err),
                } = &entry.node
                    && value.starts_with('{')
                {
                    ctx.error(entry, ErrorKind::Syntax, err.clone());
                    return None;
                }
                if word == "everything" {
                    Some(Self(AgentPermissions::Everything))
                } else {
                    ctx.error(
                        entry,
                        ErrorKind::Deserialize,
                        format!(
                            "invalid value: string {word:?}, expected \"everything\" or a table \
                             with `rules`, `search` and `subagents`"
                        ),
                    );
                    None
                }
            }
            Node::Table(_) => {
                let restricted = <RestrictedPermissionsArg as Value>::read(entry, ctx)?;
                Some(Self(AgentPermissions::Restricted {
                    rules: restricted.rules.into_values().map(|rule| rule.0).collect(),
                    search: restricted.search,
                    subagents: restricted.subagents,
                }))
            }
            other => {
                ctx.error(
                    entry,
                    ErrorKind::Deserialize,
                    format!(
                        "invalid type: {}, expected \"everything\" or a table with `rules`, \
                         `search` and `subagents`",
                        other.type_name()
                    ),
                );
                None
            }
        }
    }
}

#[derive(Debug)]
struct RuleArg(AgentRule);

#[derive(Debug, Clone, Copy, Clic)]
enum Kind {
    Read,
    Write,
    Command,
    Fetch,
    Mcp,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Read => "read",
            Kind::Write => "write",
            Kind::Command => "command",
            Kind::Fetch => "fetch",
            Kind::Mcp => "mcp",
        }
    }
}

#[derive(Debug, Clone, Copy, Clic)]
enum Ruling {
    Allow,
    Ask,
    Deny,
}

impl From<Ruling> for AgentRuling {
    fn from(ruling: Ruling) -> AgentRuling {
        match ruling {
            Ruling::Allow => AgentRuling::Allow,
            Ruling::Ask => AgentRuling::Ask,
            Ruling::Deny => AgentRuling::Deny,
        }
    }
}

#[derive(Debug, Clic)]
struct RuleKeysArg {
    /// Action kind covered by this rule (`read`, `write`, `command`, `fetch`, `mcp`).
    kind: Kind,
    /// Target path for `read` or `write` (starts at the conversation folder).
    path: Option<PathBuf>,
    /// Target command prefix words for `command`.
    command: Option<String>,
    /// Target domain for `fetch`.
    domain: Option<String>,
    /// Target MCP server name for `mcp`.
    server: Option<String>,
    /// Target MCP tool name for `mcp`.
    tool: Option<String>,
    /// Decision (`allow`, `ask`, `deny`).
    decision: Ruling,
}

impl Value for RuleArg {
    const TYPE_SPEC: TypeSpec = <RuleKeysArg as Value>::TYPE_SPEC;

    fn read(entry: &Entry, ctx: &mut ReadCtx) -> Option<Self> {
        let keys = <RuleKeysArg as Value>::read(entry, ctx)?;
        let kind = keys.kind.as_str();
        let targets = [
            ("path", keys.path.is_some(), ["read", "write"].as_slice()),
            ("command", keys.command.is_some(), &["command"]),
            ("domain", keys.domain.is_some(), &["fetch"]),
            ("server", keys.server.is_some(), &["mcp"]),
            ("tool", keys.tool.is_some(), &["mcp"]),
        ];
        let mut valid = true;
        for (key, given, kinds) in targets {
            if given && !kinds.contains(&kind) {
                let kinds = kinds.join("` or `");
                ctx.error(
                    entry,
                    ErrorKind::Validation,
                    format!("`{key}` is for a rule of kind `{kinds}`"),
                );
                valid = false;
            }
        }
        let covers = match keys.kind {
            Kind::Read => Covers::Read(keys.path),
            Kind::Write => Covers::Write(keys.path),
            Kind::Command => match keys.command {
                Some(command) => {
                    let words: Vec<String> = command.split_whitespace().map(String::from).collect();
                    if words.is_empty() {
                        ctx.error(entry, ErrorKind::Validation, "`command` holds no word");
                        return None;
                    }
                    Covers::Command(Some(words))
                }
                None => Covers::Command(None),
            },
            Kind::Fetch => Covers::Fetch(keys.domain),
            Kind::Mcp => Covers::Mcp {
                server: keys.server,
                tool: keys.tool,
            },
        };
        valid.then_some(Self(AgentRule {
            covers,
            decision: keys.decision.into(),
        }))
    }
}

impl CliArgs {
    fn into_parts(self) -> (Run, Subcommand) {
        let program = self.program.map(|written| {
            let is_path =
                written.text.contains('/') || (cfg!(windows) && written.text.contains('\\'));
            if is_path {
                written.resolve()
            } else {
                PathBuf::from(written.text)
            }
        });
        let run = Run {
            cli: self.cli.into(),
            program,
            arguments: self.arguments,
            env: self.env,
            cwd: self.cwd.map(ClicPath::into_inner),
            home: self.home.map(ClicPath::into_inner),
            prompt: self.prompt,
            conversation: Conversation {
                resume: self.conversation.resume,
                fork: self.conversation.fork,
                instructions: self.conversation.instructions,
                model: self.conversation.model,
                effort: self.conversation.effort,
                stream: self.conversation.stream.into(),
                mcp_servers: self
                    .conversation
                    .mcp_servers
                    .into_iter()
                    .map(|(name, server)| (name, server.0))
                    .collect(),
                output_schema: self.conversation.output_schema.map(|schema| schema.0),
                permissions: self.conversation.permissions.0,
                used: Usage {
                    input: self.conversation.used.input,
                    cached: self.conversation.used.cached,
                    stored: self.conversation.used.stored,
                    output: self.conversation.used.output,
                },
            },
        };
        (run, self.command)
    }
}

fn main() -> ExitCode {
    let args = CliArgs::parse();
    let (run, command) = args.into_parts();
    let status = match command {
        Subcommand::Terminal => run
            .terminal()
            .map(status)
            .map_err(|error| failed(&run, error).into()),
        Subcommand::Status => print_json(&run.status()),
        Subcommand::Models => report(&run, run.models()),
        Subcommand::Sessions { action } => sessions_cmd(&run, action),
        Subcommand::SignIn => errand(&run, Operation::SignIn),
        Subcommand::Account => errand(&run, Operation::Read),
        Subcommand::SignOut => errand(&run, Operation::SignOut),
        Subcommand::Run => converse(&run),
    };
    ExitCode::from(status.unwrap_or_else(|error| {
        eprintln!("agent: {error}");
        exit::FAILED
    }))
}

/// Serializes a value as a single JSON line on stdout.
fn print_json(value: &impl serde::Serialize) -> Result<u8, Box<dyn Error>> {
    let mut printed = io::stdout().lock();
    writeln!(printed, "{}", serde_json::to_string(value)?)?;
    Ok(exit::OK)
}

/// Runs a `sessions` subcommand and prints its JSON result.
fn sessions_cmd(run: &Run, action: SessionCommand) -> Result<u8, Box<dyn Error>> {
    match action {
        SessionCommand::List => report(run, run.sessions()),
        SessionCommand::Read { id } => report(run, run.session_read(&id)),
        SessionCommand::Fork { id } => {
            #[derive(serde::Serialize)]
            struct Forked {
                id: String,
            }
            report(run, run.session_fork(&id).map(|id| Forked { id }))
        }
        SessionCommand::Delete { id } => report(run, run.session_delete(&id)),
        SessionCommand::Files { id } => report(run, run.session_files(&id)),
    }
}

/// Prints a fallible library result as JSON, mapping `ErrandFailed` to exit 1.
fn report<T: serde::Serialize>(
    run: &Run,
    result: Result<T, AgentError>,
) -> Result<u8, Box<dyn Error>> {
    match result {
        Ok(value) => print_json(&value),
        Err(AgentError::ErrandFailed(reason)) => {
            eprintln!("agent: {reason}");
            Ok(exit::ERROR)
        }
        Err(error) => Err(failed(run, error).into()),
    }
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
            Ok(exit::OK)
        }
        Err(AgentError::ErrandFailed(reason)) => {
            eprintln!("agent: {reason}");
            Ok(exit::ERROR)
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
    let exited = ended.code().map(exit::exited);
    #[cfg(unix)]
    let exited = exited.or_else(|| ended.signal().map(exit::signaled));
    exited.unwrap_or(exit::FAILED)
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
