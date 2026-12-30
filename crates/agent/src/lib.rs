#![cfg_attr(feature = "run", doc = include_str!("../README.md"))]
#![cfg_attr(
    not(feature = "run"),
    doc = "Speak to the CLI of a coding agent through one interface."
)]
#![warn(missing_docs)]

mod account;
mod antigravity;
mod claude;
mod codex;
mod json;
mod models;
#[cfg(feature = "run")]
mod os;
mod rules;
#[cfg(feature = "run")]
mod run;
mod sessions;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

pub use crate::account::{API_KEY_WARNING, AuthMode, CliStatus, Errand, Link, Operation, Outcome};
pub use crate::models::{ModelInfo, Models};
pub use crate::rules::{Action, Covers, Permissions, Rule, Ruling};
#[cfg(feature = "run")]
pub use crate::run::{Doing, Request, Run, Running, Speaker};
pub use crate::sessions::{
    SessionFiles, SessionInfo, Transcript, Turn, parse_antigravity_list, parse_antigravity_load,
    parse_claude_transcript, parse_codex_list, parse_codex_transcript, session_files,
    validate_session_id,
};

/// Errors returned by the library.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// This CLI needs a home folder of its own before its program starts.
    MissingHome {
        /// The CLI whose configuration files require an isolated home folder.
        cli: Cli,
    },
    /// This CLI's own screen does not support an option of the conversation.
    UnsupportedScreen {
        /// The CLI whose interactive screen rejected the option.
        cli: Cli,
        /// Human-readable reason explaining the unsupported option.
        reason: String,
    },
    /// An account errand failed for this reason.
    ErrandFailed(String),
    /// An operating-system or I/O operation failed.
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::MissingHome { cli } => {
                let name = match cli {
                    Cli::ClaudeCode => "Claude Code",
                    Cli::Codex => "Codex",
                    Cli::Antigravity => "Antigravity",
                };
                write!(
                    f,
                    "{name} needs a home folder of its own, where its settings take the place of \
                     the ones there"
                )
            }
            Error::UnsupportedScreen { reason, .. } | Error::ErrandFailed(reason) => {
                f.write_str(reason)
            }
            Error::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        Error::Io(error)
    }
}

/// The CLI of a coding agent.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Cli {
    /// Anthropic's `claude`.
    ClaudeCode,
    /// OpenAI's `codex`.
    Codex,
    /// Google's `agy`.
    Antigravity,
}

impl Cli {
    /// The name of its program, as its makers install it, which is looked
    /// for where the system looks for programs.
    pub fn program(self) -> &'static str {
        match self {
            Cli::ClaudeCode => "claude",
            Cli::Codex => "codex",
            Cli::Antigravity => "agy",
        }
    }

    /// The arguments that open the CLI's own screen for a conversation, as
    /// when a person starts it in a terminal: the person types and
    /// answers there. The rules of the conversation do not apply: the CLI
    /// asks the person, as it is set to. The error names what this screen
    /// has no place for.
    pub fn screen(self, conversation: &Conversation) -> Result<Vec<String>, Error> {
        match self {
            Cli::ClaudeCode => Ok(claude::options(conversation)),
            Cli::Codex => codex::screen(conversation)
                .map_err(|reason| Error::UnsupportedScreen { cli: self, reason }),
            Cli::Antigravity => antigravity::screen(conversation)
                .map_err(|reason| Error::UnsupportedScreen { cli: self, reason }),
        }
    }

    /// What the program of this CLI needs around it.
    pub fn needs(self) -> Needs {
        match self {
            Cli::ClaudeCode => claude::NEEDS,
            Cli::Codex => codex::NEEDS,
            Cli::Antigravity => antigravity::NEEDS,
        }
    }
}

/// What the program of a CLI needs around it to work, whoever starts it and
/// wherever it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Needs {
    /// The destinations it must reach when its login is the one of a
    /// subscription, each as a host and a port: to work, to renew its login,
    /// and for the errands on its account. It asks for others, such as those
    /// of its telemetry, and works without them.
    pub destinations: &'static [(&'static str, u16)],
    /// Additional or alternate destinations used when authenticated with a
    /// pay-as-you-go API key instead of a subscription login.
    pub api_destinations: &'static [(&'static str, u16)],
    /// Environment variables that switch the CLI into (discouraged) API-key
    /// authentication mode.
    pub api_key_env: &'static [&'static str],
    /// The file that holds its subscription login on Linux, from the home
    /// folder of the user it runs as.
    pub login: &'static str,
    /// The folder that holds its saved conversations, from that home folder:
    /// one that is to be resumed has to be there, under the id it has.
    pub conversations: &'static str,
    /// Configuration and settings files or folders the CLI reads under its
    /// home folder.
    pub settings: &'static [&'static str],
    /// All state, history, cache, and database paths the CLI creates under its
    /// home folder.
    pub state_paths: &'static [&'static str],
    /// The environment that keeps it from replacing itself with a newer
    /// version.
    pub no_update: &'static [(&'static str, &'static str)],
    /// The variables of the environment that put its settings or its login
    /// elsewhere than under its home folder (including desktop keyring buses
    /// that would share a login across isolated home folders). A run that
    /// names a home folder runs without them.
    pub elsewhere: &'static [&'static str],
}

/// How a CLI is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Mode {
    /// One prompt and one turn: the program reads the prompt and works.
    /// Nobody answers it, so what the rules ask for is denied.
    OneShot,
    /// As many turns as the caller sends messages. The caller is asked what
    /// the rules ask for, and a turn can be interrupted.
    Chat,
}

/// How the agent's text and reasoning are delivered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Stream {
    /// Only complete [`Event::Text`] and [`Event::Thinking`] blocks.
    #[default]
    Blocks,
    /// Only incremental [`Event::TextDelta`] and [`Event::ThinkingDelta`] chunks.
    Deltas,
    /// Both incremental deltas as they arrive and complete blocks once finished.
    Both,
}

/// An MCP server attached to a conversation.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(tag = "transport", rename_all = "kebab-case"))]
pub enum McpServer {
    /// A local MCP server launched over standard input and output.
    Stdio {
        /// Executable name or path for the MCP server process.
        command: String,
        /// Command-line arguments passed to the MCP server.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "Vec::is_empty")
        )]
        args: Vec<String>,
        /// Environment variables set for the MCP server process.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "BTreeMap::is_empty")
        )]
        env: BTreeMap<String, String>,
    },
    /// A remote MCP server reached over streamable HTTP.
    Http {
        /// Endpoint URL of the remote MCP server.
        url: String,
        /// Additional HTTP headers sent with each request.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "BTreeMap::is_empty")
        )]
        headers: BTreeMap<String, String>,
    },
}

/// What a conversation is opened with. It takes place in the folder where
/// the caller starts the program.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct Conversation {
    /// The id of an earlier conversation to go on with, as an
    /// [`Event::Conversation`] gave it. `None` starts a new one.
    pub resume: Option<String>,
    /// When `true` alongside [`Conversation::resume`], fork the resumed
    /// conversation into a new conversation id instead of appending to the
    /// original.
    pub fork: bool,
    /// Instructions for the agent, added to the ones its CLI gives it.
    pub instructions: Option<String>,
    /// The model, under the name the CLI knows it by. `None` leaves the
    /// choice to the CLI.
    pub model: Option<String>,
    /// How hard the model thinks, under the name the CLI knows the level
    /// by. `None` leaves the choice to the CLI.
    pub effort: Option<String>,
    /// How text and reasoning are delivered: complete blocks, incremental
    /// deltas, or both.
    pub stream: Stream,
    /// Named MCP servers attached to the conversation.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "BTreeMap::is_empty"))]
    pub mcp_servers: BTreeMap<String, McpServer>,
    /// Optional JSON Schema constraining the agent's final response.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub output_schema: Option<Value>,
    /// What the agent may do without asking during the conversation.
    pub permissions: Permissions,
    /// The tokens that the conversation used before, for one that is
    /// resumed: what the last [`Event::Usage`] of its earlier runs said.
    /// The count goes on from there. A CLI that counts the whole
    /// conversation itself is taken at its word instead.
    pub used: Usage,
}

/// A user message sent to the agent, made of one or more content blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Message {
    /// Ordered text and image blocks making up the message.
    pub content: Vec<Content>,
}

impl Message {
    /// A message holding a single text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![Content::Text(text.into())],
        }
    }
}

/// One content block in a user [`Message`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Content {
    /// Plain text.
    Text(String),
    /// An inline image as base64-encoded bytes and MIME media type (for
    /// example `"image/png"`).
    Image {
        /// Standard base64-encoded image bytes.
        data: String,
        /// MIME media type of the image (such as `"image/png"`).
        media_type: String,
    },
}

impl Content {
    /// Encodes raw image bytes as base64 into a [`Content::Image`] block.
    pub fn image_bytes(bytes: &[u8], media_type: impl Into<String>) -> Self {
        Self::Image {
            data: encode_base64(bytes),
            media_type: media_type.into(),
        }
    }
}

/// Standard RFC 4648 base64 encoding with `=` padding.
fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// The caller's answer to a request for a permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Decision {
    /// Allow this single request.
    Allow,
    /// Allow, and allow the same action from now on, for as long as the
    /// session lasts, without asking. An action that does not name what it
    /// acts on, such as the use of a tool of the CLI's own, is allowed this
    /// once.
    AllowAlways,
    /// Deny this request.
    Deny,
}

/// What a program says, in the terms that all CLIs share.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Event {
    /// The id of the conversation, to resume it with. It comes once, and
    /// again if the id changes.
    Conversation(String),
    /// Text the agent wrote.
    Text(String),
    /// An incremental chunk of text the agent is writing.
    TextDelta(String),
    /// Reasoning the agent shows.
    Thinking(String),
    /// An incremental chunk of reasoning the agent is showing.
    ThinkingDelta(String),
    /// The agent starts to use a tool. `action` classifies the call in shared
    /// terms across all CLIs; `name` and `input` keep the CLI's own tool call.
    ToolCall {
        /// Identifier matching the subsequent [`Event::ToolResult`].
        id: String,
        /// Unified action classification shared across all CLIs.
        action: Action,
        /// Tool name as reported by the CLI.
        name: String,
        /// Raw tool input payload as reported by the CLI.
        input: Value,
        /// Structured file edits associated with this tool call, if any.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "Vec::is_empty")
        )]
        diffs: Vec<Diff>,
    },
    /// The use of a tool ended. A [`Event::ToolCall`] with the same id
    /// came before.
    ToolResult {
        /// Identifier of the matching [`Event::ToolCall`].
        id: String,
        /// Text output or error message returned by the tool.
        output: String,
        /// Whether the tool invocation failed or was refused.
        failed: bool,
    },
    /// The agent asks whether it may do something that the rules ask for,
    /// and waits for [`Session::answer`] with this id. The tool and its
    /// input are the ones of its CLI, to show.
    Permission {
        /// Identifier to pass back to [`Session::answer`].
        id: String,
        /// Unified action requested by the agent.
        action: Action,
        /// Native tool name as reported by the CLI.
        tool: String,
        /// Native tool input payload as reported by the CLI.
        input: Value,
    },
    /// The agent asks the caller one or more questions and waits for
    /// [`Session::reply`] with this id.
    Question {
        /// Identifier to pass back to [`Session::reply`].
        id: String,
        /// Ordered questions presented to the caller.
        questions: Vec<Question>,
    },
    /// A pending permission or question request was cancelled by the CLI
    /// (mid-turn, on interrupt, or when its turn ended) and no longer waits
    /// for an answer or reply.
    Cancelled {
        /// Identifier of the cancelled permission or question request.
        request: String,
    },
    /// The tokens that the conversation used so far, from its start,
    /// earlier runs of its program included.
    Usage(Usage),
    /// Current occupancy of the model's context window.
    Context(Context),
    /// The agent's current plan or checklist of steps.
    Plan(Plan),
    /// The turn is over.
    Ended(End),
    /// A message that has no meaning in these terms, as the program wrote
    /// it. A line that is not JSON comes as a text.
    Other(Value),
}

/// A question the agent asks the caller, awaiting [`Session::reply`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Question {
    /// Identifier used as the key in the answers map passed to [`Session::reply`].
    pub id: String,
    /// Short label or header for the question, if the CLI gave one.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub header: Option<String>,
    /// Full question text shown to the user.
    pub prompt: String,
    /// Predefined choices; empty when the question expects free-form text.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub options: Vec<QuestionOption>,
    /// Whether multiple options may be selected.
    #[cfg_attr(feature = "serde", serde(default))]
    pub multi_select: bool,
    /// Whether the answer is sensitive (such as a secret or token).
    #[cfg_attr(feature = "serde", serde(default))]
    pub secret: bool,
}

/// One selectable option in a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct QuestionOption {
    /// Display label and answer value for this option.
    pub label: String,
    /// Optional explanatory description of this option.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub description: Option<String>,
}

/// A file edit attached to an [`Event::ToolCall`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Diff {
    /// File path affected by the edit.
    pub path: PathBuf,
    /// Previous text replaced by the edit, when reported.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub old: Option<String>,
    /// New text written by the edit, when reported.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub new: Option<String>,
    /// Unified patch text when the CLI reports a patch instead of old and new
    /// text.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub patch: Option<String>,
}

/// How a turn ended.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum End {
    /// The turn completed normally.
    Done,
    /// The caller interrupted it.
    Interrupted,
    /// The resumed or forked conversation id was not found by the CLI.
    SessionNotFound(String),
    /// Authentication is missing or expired and the user must sign in.
    AuthRequired(String),
    /// It failed, for this reason.
    Failed(String),
}

/// Classifies a CLI failure reason into [`End::SessionNotFound`],
/// [`End::AuthRequired`], or [`End::Failed`], preserving the raw text.
pub(crate) fn classify_failure(
    reason: String,
    resumed: bool,
    session_not_found: bool,
    auth_required: bool,
) -> End {
    let lower = reason.to_ascii_lowercase();
    let missing_session = session_not_found
        || lower.contains("no conversation found with session id")
        || lower.contains("no rollout found for thread")
        || lower.contains("thread not found")
        || lower.contains("session not found")
        || lower.contains("conversation not found")
        || (resumed && lower.contains("failed to read session"));
    if missing_session {
        return End::SessionNotFound(reason);
    }
    let needs_auth = auth_required
        || lower.contains("not logged in")
        || lower.contains("please run /login")
        || lower.contains("authentication required")
        || lower.contains("authentication failed")
        || lower.contains("authentication_failed")
        || lower.contains("please sign in")
        || lower.contains("unauthenticated")
        || lower.contains("unauthorized")
        || lower.contains("invalid api key")
        || lower.contains("oauth token has expired")
        || lower.contains("token expired")
        || lower.contains("no credential");
    if needs_auth {
        return End::AuthRequired(reason);
    }
    End::Failed(reason)
}

/// The tokens that a conversation used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct Usage {
    /// The tokens the model read, those it read from a cache and those it
    /// wrote to one included.
    pub input: u64,
    /// The tokens it read from a cache.
    pub cached: u64,
    /// The tokens it wrote to a cache, to read them from there later.
    pub stored: u64,
    /// The tokens it wrote, its reasoning included.
    pub output: u64,
}

/// Current occupancy of the model's context window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Context {
    /// Tokens currently occupying the context window.
    pub used: u64,
    /// Maximum tokens the model's context window holds.
    pub size: u64,
}

/// A plan or checklist of steps the agent is working through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Plan {
    /// Optional summary or rationale accompanying the plan.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub explanation: Option<String>,
    /// Ordered steps in the plan.
    pub steps: Vec<Step>,
}

/// One step in an agent's [`Plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Step {
    /// Human-readable description of the step.
    pub description: String,
    /// Current progress state of the step.
    pub status: StepStatus,
}

/// Progress state of a [`Step`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum StepStatus {
    /// Not started yet.
    Pending,
    /// Currently being worked on.
    InProgress,
    /// Finished successfully.
    Done,
    /// Skipped or cancelled.
    Skipped,
    /// Ended in failure.
    Failed,
}

/// Normalizes a CLI-specific step status string into [`StepStatus`].
pub(crate) fn step_status(raw: &str) -> StepStatus {
    match raw {
        "in_progress" | "inProgress" | "in-progress" => StepStatus::InProgress,
        "completed" | "done" => StepStatus::Done,
        "skipped" | "cancelled" | "canceled" => StepStatus::Skipped,
        "failed" => StepStatus::Failed,
        _ => StepStatus::Pending,
    }
}

impl Usage {
    /// The tokens of both.
    fn added(self, more: Usage) -> Usage {
        Usage {
            input: self.input + more.input,
            cached: self.cached + more.cached,
            stored: self.stored + more.stored,
            output: self.output + more.output,
        }
    }
}

/// One limit of the plan of an account.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Limit {
    /// The models it covers, as the CLI names them. `None` covers the
    /// whole plan.
    pub covers: Option<String>,
    /// The length of the window the limit counts over, in minutes, when
    /// the CLI says it.
    pub window_minutes: Option<u64>,
    /// The share of the limit that is used, from 0 to 1.
    pub used: f64,
    /// When the window starts again, in seconds since 1970, when the CLI
    /// says it. A window that has not started has no end yet.
    pub resets_at: Option<u64>,
}

/// What a program said, and what to write back to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// Normalized events produced by the bytes just read.
    pub events: Vec<Event>,
    /// Bytes to write to the program's input, if any.
    pub reply: Vec<u8>,
}

/// One run of a CLI's program, from the side of whoever started it.
///
/// It starts nothing and reads nothing by itself. The caller starts the
/// program with [`Session::arguments`], writes to its standard input the
/// bytes that the session gives, and passes what the program writes on its
/// standard output to [`Session::read`].
pub struct Session {
    arguments: Vec<String>,
    /// The files to write in the home folder of the program.
    files: Vec<(PathBuf, Vec<u8>)>,
    mode: Mode,
    stream: Stream,
    chat: Box<dyn Chat + Send>,
    permissions: Permissions,
    /// The folder of the conversation, where the paths of the rules start.
    folder: PathBuf,
    /// The actions that the caller allowed from now on.
    allowed: Vec<Action>,
    /// The action of each request that waits for the caller's answer, by
    /// its id.
    asked: HashMap<String, Action>,
    /// The ids of question requests waiting for the caller's reply.
    questions: HashSet<String>,
    /// Arrival order of pending permission and question ids for deterministic
    /// cancellation events on turn end.
    pending_order: Vec<String>,
    /// Whether the caller has nothing more to write in a one-shot run.
    done_writing: bool,
    /// The start of a line whose end has not come yet.
    unread: Vec<u8>,
    /// The id of the conversation, once the program has given it.
    conversation: Option<String>,
    /// The tokens that the conversation used so far.
    used: Usage,
}

/// What the program of a CLI is started with, and how to speak with it.
pub(crate) struct Setup {
    pub arguments: Vec<String>,
    /// The files to write in its home folder, each at its path from there.
    pub files: Vec<(PathBuf, Vec<u8>)>,
    pub chat: Box<dyn Chat + Send>,
}

/// The chat protocol of one CLI, in which the program takes messages and
/// asks for permissions. Its messages are JSON values, one per line. A
/// one-shot run is a chat of one message that nobody answers.
///
/// The program is set to ask before everything it does. A request becomes
/// an [`Event::Permission`] that names its action, but for the CLI's tools
/// that act on nothing outside the conversation, which the chat allows by
/// itself.
pub(crate) trait Chat {
    /// The messages a program needs before the first message of the caller.
    fn opening(&mut self) -> Vec<Value>;
    /// The messages that send a user message of the caller.
    fn send(&mut self, message: &Message) -> Vec<Value>;
    /// The messages that answer a request for a permission: they allow it,
    /// or deny it.
    fn answer(&mut self, request: &str, allow: bool) -> Vec<Value>;
    /// The messages that reply to a question request, or decline it when
    /// `answers` is `None`.
    fn reply(
        &mut self,
        request: &str,
        answers: Option<&BTreeMap<String, Vec<String>>>,
    ) -> Vec<Value>;
    /// The messages that stop the turn.
    fn interrupt(&mut self) -> Vec<Value>;
    /// The messages that switch the model mid-conversation, if any.
    fn set_model(&mut self, model: &str) -> Vec<Value>;
    /// The messages that switch the reasoning effort mid-conversation, if any.
    fn set_effort(&mut self, effort: &str) -> Vec<Value>;
    /// Whether a message waits to be sent, or a turn is not over.
    fn busy(&self) -> bool;
    /// Whether the program counts the tokens of each turn, which the
    /// session adds up, rather than those of the whole conversation.
    fn counts_turns(&self) -> bool;
    /// Reads one message of the program: the events it stands for, the
    /// messages to write back, and any pending request ids the program
    /// cancelled.
    fn read(
        &mut self,
        message: &Value,
        events: &mut Vec<Event>,
        replies: &mut Vec<Value>,
        cancelled: &mut Vec<String>,
    );
}

impl Session {
    /// Prepares a run of a conversation that takes place in this folder,
    /// from the root: the program is started there, and the paths of the
    /// rules start there. Nothing has happened yet.
    pub fn new(cli: Cli, mode: Mode, conversation: &Conversation, folder: &Path) -> Session {
        let setup = match cli {
            Cli::ClaudeCode => claude::session(conversation),
            Cli::Codex => codex::session(conversation),
            Cli::Antigravity => antigravity::session(conversation),
        };
        Session {
            arguments: setup.arguments,
            files: setup.files,
            mode,
            stream: conversation.stream,
            chat: setup.chat,
            permissions: conversation.permissions.clone(),
            folder: folder.to_owned(),
            allowed: Vec::new(),
            asked: HashMap::new(),
            questions: HashSet::new(),
            pending_order: Vec::new(),
            done_writing: false,
            unread: Vec::new(),
            conversation: None,
            used: conversation.used,
        }
    }

    /// The arguments to start the program with. Which binary to start is
    /// the caller's choice.
    pub fn arguments(&self) -> &[String] {
        &self.arguments
    }

    /// The files to write in the home folder of the program before it
    /// starts, each at its path from there with what it holds. They set the
    /// program to ask before everything, where only a file can. The program
    /// needs a home folder of its own when there are any, since they take
    /// the place of what was there.
    pub fn files(&self) -> &[(PathBuf, Vec<u8>)] {
        &self.files
    }

    /// What to write once the program has started.
    pub fn opening(&mut self) -> Vec<u8> {
        lines(&self.chat.opening())
    }

    /// What to write to send a plain-text message to the agent. A one-shot
    /// run takes one message, its prompt.
    pub fn message(&mut self, text: &str) -> Vec<u8> {
        self.send(&Message::text(text))
    }

    /// What to write to send a structured message (text and/or images) to the
    /// agent.
    pub fn send(&mut self, message: &Message) -> Vec<u8> {
        lines(&self.chat.send(message))
    }

    /// Whether the caller of a one-shot run has nothing more to write, and
    /// closes the program's input: the program then ends by itself. This
    /// comes once the turn has ended.
    ///
    /// It never comes in a chat, which the caller ends when it wants, by
    /// closing the program's input.
    pub fn done_writing(&self) -> bool {
        self.done_writing
    }

    /// What to write to answer the request for a permission that an
    /// [`Event::Permission`] carried. It is nothing when no request with
    /// this id waits for an answer.
    pub fn answer(&mut self, request: &str, decision: Decision) -> Vec<u8> {
        let Some(action) = self.asked.remove(request) else {
            return Vec::new();
        };
        self.pending_order.retain(|id| id != request);
        // An action that names nothing would stand for all of its kind.
        if decision == Decision::AllowAlways && action.named() {
            self.allowed.push(action);
        }
        lines(&self.chat.answer(request, decision != Decision::Deny))
    }

    /// What to write to reply to the questions that an [`Event::Question`]
    /// carried. Pass `Some(answers)` mapping each question's `id` to its
    /// selected option(s) or free-form answer(s), or `None` to decline. It is
    /// nothing when no question with this id waits for a reply.
    pub fn reply(
        &mut self,
        request: &str,
        answers: Option<&BTreeMap<String, Vec<String>>>,
    ) -> Vec<u8> {
        if !self.questions.remove(request) {
            return Vec::new();
        }
        self.pending_order.retain(|id| id != request);
        lines(&self.chat.reply(request, answers))
    }

    /// Whether a chat has work that is not over: a message that the session
    /// holds until the program can take it, or a turn that has not ended.
    /// A program whose input is closed meanwhile may drop that work.
    pub fn busy(&self) -> bool {
        self.chat.busy()
    }

    /// What to write to stop the turn. The turn then ends as
    /// [`End::Interrupted`].
    ///
    /// It is nothing in a one-shot run, which stops when the caller ends
    /// its program.
    pub fn interrupt(&mut self) -> Vec<u8> {
        match self.mode {
            Mode::Chat => lines(&self.chat.interrupt()),
            Mode::OneShot => Vec::new(),
        }
    }

    /// What to write to switch the model for subsequent turns of a chat.
    /// Returns nothing in a one-shot run, or for a CLI that applies the
    /// change on the next turn's request.
    pub fn set_model(&mut self, model: &str) -> Vec<u8> {
        match self.mode {
            Mode::Chat => lines(&self.chat.set_model(model)),
            Mode::OneShot => Vec::new(),
        }
    }

    /// What to write to switch the reasoning effort level for subsequent turns
    /// of a chat. Returns nothing in a one-shot run, or for a CLI that applies
    /// the change on the next turn's request.
    pub fn set_effort(&mut self, effort: &str) -> Vec<u8> {
        match self.mode {
            Mode::Chat => lines(&self.chat.set_effort(effort)),
            Mode::OneShot => Vec::new(),
        }
    }

    /// Reads bytes that the program wrote, cut anywhere. A line whose end
    /// has not come is kept for the next call.
    pub fn read(&mut self, bytes: &[u8]) -> Reading {
        // What was kept holds no end of line: the search starts after it.
        let mut searched = self.unread.len();
        self.unread.extend_from_slice(bytes);
        let (mut events, mut replies) = (Vec::new(), Vec::new());
        let (mut line_events, mut line_cancelled) = (Vec::new(), Vec::new());
        let mut start = 0;
        while let Some(length) = self.unread[searched..]
            .iter()
            .position(|byte| *byte == b'\n')
        {
            let line = &self.unread[start..searched + length];
            start = searched + length + 1;
            searched = start;
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match serde_json::from_slice::<Value>(line) {
                Ok(message) => {
                    line_events.clear();
                    line_cancelled.clear();
                    self.chat.read(
                        &message,
                        &mut line_events,
                        &mut replies,
                        &mut line_cancelled,
                    );
                    for event in line_events.drain(..) {
                        match event {
                            Event::TextDelta(_) | Event::ThinkingDelta(_)
                                if self.stream == Stream::Blocks => {}
                            Event::Text(_) | Event::Thinking(_)
                                if self.stream == Stream::Deltas => {}
                            Event::Usage(usage) => {
                                self.used = match self.chat.counts_turns() {
                                    true => self.used.added(usage),
                                    false => usage,
                                };
                                events.push(Event::Usage(self.used));
                            }
                            Event::Permission {
                                id,
                                action,
                                tool,
                                input,
                            } => {
                                let ruling = match self.permissions.decide(&action, &self.folder) {
                                    _ if self.allowed.contains(&action) => Ruling::Allow,
                                    // Nobody answers a one-shot run.
                                    Ruling::Ask if self.mode == Mode::OneShot => Ruling::Deny,
                                    ruling => ruling,
                                };
                                if ruling == Ruling::Ask {
                                    self.asked.insert(id.clone(), action.clone());
                                    self.pending_order.push(id.clone());
                                    events.push(Event::Permission {
                                        id,
                                        action,
                                        tool,
                                        input,
                                    });
                                } else {
                                    replies.extend(self.chat.answer(&id, ruling == Ruling::Allow));
                                }
                            }
                            Event::Question { id, questions } => {
                                if self.mode == Mode::OneShot {
                                    replies.extend(self.chat.reply(&id, None));
                                } else {
                                    self.questions.insert(id.clone());
                                    self.pending_order.push(id.clone());
                                    events.push(Event::Question { id, questions });
                                }
                            }
                            Event::Ended(end) => {
                                self.done_writing |= self.mode == Mode::OneShot;
                                // The program no longer waits for the answers it asked for
                                // during the turn; emit unified cancellation events first.
                                for id in self.pending_order.drain(..) {
                                    if self.asked.remove(&id).is_some()
                                        || self.questions.remove(&id)
                                    {
                                        events.push(Event::Cancelled { request: id });
                                    }
                                }
                                self.asked.clear();
                                self.questions.clear();
                                events.push(Event::Ended(end));
                            }
                            Event::Conversation(id)
                                if id.is_empty() || self.conversation.as_ref() == Some(&id) => {}
                            Event::Conversation(id) => {
                                self.conversation = Some(id.clone());
                                events.push(Event::Conversation(id));
                            }
                            other => events.push(other),
                        }
                    }
                    for id in line_cancelled.drain(..) {
                        let was_pending =
                            self.asked.remove(&id).is_some() || self.questions.remove(&id);
                        if was_pending {
                            self.pending_order.retain(|pending| pending != &id);
                            events.push(Event::Cancelled { request: id });
                        }
                    }
                }
                Err(_) => {
                    let line = String::from_utf8_lossy(line).into_owned();
                    events.push(Event::Other(Value::String(line)));
                }
            }
        }
        self.unread.drain(..start);
        Reading {
            events,
            reply: lines(&replies),
        }
    }
}

/// The bytes of these messages, one per line.
fn lines(messages: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for message in messages {
        bytes.extend_from_slice(message.to_string().as_bytes());
        bytes.push(b'\n');
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::encode_base64;

    #[test]
    fn base64_matches_rfc_4648_vectors() {
        let vectors = [
            (b"".as_slice(), ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ];
        for (raw, expected) in vectors {
            assert_eq!(encode_base64(raw), expected);
        }
    }
}
