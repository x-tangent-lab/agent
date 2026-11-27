#![doc = include_str!("../README.md")]

mod acp;
mod antigravity;
mod claude;
mod codex;
mod json;
#[cfg(feature = "serde")]
mod read;
mod run;

use serde_json::Value;

pub use crate::run::{Request, Run, Running, Speaker};

/// The CLI of a coding agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Cli {
    /// Anthropic's `claude`.
    ClaudeCode,
    /// OpenAI's `codex`.
    Codex,
    /// Google's `agy`.
    Antigravity,
    /// Any program that speaks the Agent Client Protocol, in its version 1,
    /// and that the library knows nothing else of. The caller gives the
    /// arguments that make the program speak it.
    Acp,
}

impl Cli {
    /// What the program of this CLI needs around it.
    pub fn needs(self) -> Needs {
        match self {
            Cli::ClaudeCode => claude::NEEDS,
            Cli::Codex => codex::NEEDS,
            Cli::Antigravity => antigravity::NEEDS,
            Cli::Acp => acp::NEEDS,
        }
    }
}

/// What the program of a CLI needs around it to work, whoever starts it and
/// wherever it runs. It is all empty for a program that the library knows
/// by its protocol alone, as with [`Cli::Acp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needs {
    /// The destinations it must reach when its login is the one of a
    /// subscription, each as a host and a port. It asks for others, such as
    /// those of its telemetry, and works without them.
    pub destinations: &'static [(&'static str, u16)],
    /// The file that holds its login on Linux, from the home folder of the
    /// user it runs as. It keeps its settings under that home folder too.
    pub login: &'static str,
    /// The folder that holds its conversations, from that home folder: one
    /// that is to be resumed has to be there, under the id it has.
    pub conversations: &'static str,
    /// The environment that keeps it from replacing itself with a newer
    /// version.
    pub no_update: &'static [(&'static str, &'static str)],
}

/// How a CLI is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// One prompt and one turn: the program reads the prompt and works.
    /// Nobody answers it, so it goes without what it would ask for.
    OneShot,
    /// As many turns as the caller sends messages. The program asks the
    /// caller for the permissions it needs, and a turn can be interrupted.
    Chat,
}

/// What a conversation is opened with. It takes place in the folder where
/// the caller starts the program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct Conversation {
    /// The id of an earlier conversation to go on with, as an
    /// [`Event::Conversation`] gave it. `None` starts a new one.
    pub resume: Option<String>,
    /// Instructions for the agent, added to the ones its CLI gives it.
    pub instructions: Option<String>,
    /// The model, under the name the CLI knows it by. `None` leaves the
    /// choice to the CLI.
    pub model: Option<String>,
    /// How hard the model thinks, under the name the CLI knows the level
    /// by. `None` leaves the choice to the CLI.
    pub effort: Option<String>,
    pub permissions: Permissions,
}

/// What the agent may do without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Permissions {
    /// What the rules of its CLI allow, which is little more than reading.
    /// For the rest it asks the caller in a chat, and goes without in a
    /// one-shot run.
    #[default]
    Ask,
    /// To change the files of its folder besides. For the rest it asks, as
    /// with [`Permissions::Ask`]. Each CLI has a setting between asking and
    /// everything, and draws this line where that setting draws it.
    Edits,
    /// Everything, with every guard of its CLI off: the agent can then do
    /// all that its program can.
    Everything,
}

/// The caller's answer to a request for a permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Decision {
    Allow,
    /// Allow, and do not ask again for what is like it for as long as the
    /// program runs, as far as its CLI offers that for this request. Where
    /// it offers nothing of the kind, this is [`Decision::Allow`].
    ///
    /// Nothing of it outlasts the program: what a CLI offers to keep in
    /// its settings is not taken.
    AllowAlways,
    Deny,
}

/// What a program says, in the terms that all CLIs share.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Event {
    /// The id of the conversation, to resume it with. It comes once, and
    /// again if the id changes.
    Conversation(String),
    /// Text the agent wrote.
    Text(String),
    /// Reasoning the agent shows.
    Thinking(String),
    /// The agent starts to use a tool. The name and the input are the ones
    /// of its CLI.
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    /// The use of a tool ended. A [`Event::ToolCall`] with the same id
    /// came before.
    ToolResult {
        id: String,
        output: String,
        failed: bool,
    },
    /// The agent asks whether it may do something, and waits for
    /// [`Session::answer`] with this id.
    Permission {
        id: String,
        tool: String,
        input: Value,
    },
    Usage(Usage),
    /// How much of the account's plan is used.
    Limits(Vec<Limit>),
    /// The turn is over.
    Ended(End),
    /// A message that has no meaning in these terms, as the program wrote
    /// it. A line that is not JSON comes as a text.
    Other(Value),
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum End {
    Done,
    /// The caller interrupted it.
    Interrupted,
    /// It failed, for this reason.
    Failed(String),
}

/// The tokens that were used.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Usage {
    pub counts: Counts,
    /// The tokens the model read, those read from a cache included.
    pub input: u64,
    /// The tokens it read from a cache.
    pub cached: u64,
    /// The tokens it wrote, its reasoning included.
    pub output: u64,
    /// What they cost in US dollars, when the CLI says it.
    pub cost: Option<f64>,
}

/// What a [`Usage`] counts. Each CLI reports one of the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Counts {
    /// The turn that just ended: the usage of a conversation is the sum.
    Turn,
    /// The whole conversation so far, earlier runs of its program
    /// included: the latest one replaces the ones before.
    Conversation,
}

/// One limit of the account's plan.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Limit {
    /// The length of the window the limit counts over, in minutes, when
    /// the CLI says it.
    pub window_minutes: Option<u64>,
    /// The share of the limit that is used, from 0 to 1.
    pub used: f64,
    /// When the window starts again, in seconds since 1970.
    pub resets_at: u64,
}

/// What a program said, and what to write back to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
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
    mode: Mode,
    wire: Wire,
    /// Whether the caller has nothing more to write in a one-shot run.
    done_writing: bool,
    /// The start of a line whose end has not come yet.
    unread: Vec<u8>,
    /// The id of the conversation, once the program has given it.
    conversation: Option<String>,
}

/// How a session speaks with its program.
pub(crate) enum Wire {
    /// The program takes one prompt as plain text, and starts once its
    /// input has ended. This reads each message it writes.
    Prompt(Reader),
    /// The program takes messages and asks for permissions. A one-shot run
    /// over it is a chat of one message that nobody answers.
    Chat(Box<dyn Chat + Send>),
}

/// Reads one message of a program: the events it stands for.
pub(crate) type Reader = Box<dyn FnMut(&Value, &mut Vec<Event>) + Send>;

/// The chat protocol of one CLI. Its messages are JSON values, one per
/// line.
pub(crate) trait Chat {
    /// The messages a program needs before the first message of the caller.
    fn opening(&mut self) -> Vec<Value>;
    /// The messages that send a message of the caller.
    fn message(&mut self, text: &str) -> Vec<Value>;
    /// The messages that answer a request for a permission.
    fn answer(&mut self, request: &str, decision: Decision) -> Vec<Value>;
    /// The messages that stop the turn.
    fn interrupt(&mut self) -> Vec<Value>;
    /// Whether a message waits to be sent, or a turn is not over.
    fn busy(&self) -> bool;
    /// Reads one message of the program: the events it stands for, and the
    /// messages to write back.
    fn read(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>);
}

impl Session {
    /// Prepares a run. Nothing has happened yet.
    pub fn new(cli: Cli, mode: Mode, conversation: &Conversation) -> Session {
        let (arguments, wire) = match cli {
            Cli::ClaudeCode => claude::session(mode, conversation),
            Cli::Codex => codex::session(mode, conversation),
            Cli::Antigravity => antigravity::session(conversation),
            Cli::Acp => acp::session(conversation),
        };
        Session {
            arguments,
            mode,
            wire,
            done_writing: false,
            unread: Vec::new(),
            conversation: None,
        }
    }

    /// The arguments to start the program with. Which binary to start is
    /// the caller's choice.
    pub fn arguments(&self) -> &[String] {
        &self.arguments
    }

    /// What to write once the program has started.
    pub fn opening(&mut self) -> Vec<u8> {
        match &mut self.wire {
            Wire::Prompt(_) => Vec::new(),
            Wire::Chat(chat) => lines(&chat.opening()),
        }
    }

    /// What to write to send a message to the agent. A one-shot run takes
    /// one message, its prompt.
    pub fn message(&mut self, text: &str) -> Vec<u8> {
        match &mut self.wire {
            Wire::Prompt(_) => {
                self.done_writing = true;
                text.as_bytes().to_vec()
            }
            Wire::Chat(chat) => lines(&chat.message(text)),
        }
    }

    /// Whether the caller of a one-shot run has nothing more to write, and
    /// closes the program's input: the program then ends by itself, when
    /// its turn is over.
    ///
    /// This comes once the prompt is given for a program that waits for the
    /// end of its input to start, and once the turn has ended for one that
    /// waits for more. It never comes in a chat, which the caller ends when
    /// it wants, by closing the program's input.
    pub fn done_writing(&self) -> bool {
        self.done_writing
    }

    /// What to write to answer the request for a permission that an
    /// [`Event::Permission`] carried. It is nothing when no request with
    /// this id waits for an answer.
    pub fn answer(&mut self, request: &str, decision: Decision) -> Vec<u8> {
        match (&mut self.wire, self.mode) {
            (Wire::Chat(chat), Mode::Chat) => lines(&chat.answer(request, decision)),
            _ => Vec::new(),
        }
    }

    /// Whether a chat has work that is not over: a message that the session
    /// holds until the program can take it, or a turn that has not ended.
    /// A program whose input is closed meanwhile may drop that work.
    pub fn busy(&self) -> bool {
        match &self.wire {
            Wire::Prompt(_) => false,
            Wire::Chat(chat) => chat.busy(),
        }
    }

    /// What to write to stop the turn. The turn then ends as
    /// [`End::Interrupted`].
    ///
    /// It is nothing in a one-shot run, which stops when the caller ends
    /// its program.
    pub fn interrupt(&mut self) -> Vec<u8> {
        match (&mut self.wire, self.mode) {
            (Wire::Chat(chat), Mode::Chat) => lines(&chat.interrupt()),
            _ => Vec::new(),
        }
    }

    /// Reads bytes that the program wrote, cut anywhere. A line whose end
    /// has not come is kept for the next call.
    pub fn read(&mut self, bytes: &[u8]) -> Reading {
        // What was kept holds no end of line: the search starts after it.
        let mut searched = self.unread.len();
        self.unread.extend_from_slice(bytes);
        let (mut events, mut replies) = (Vec::new(), Vec::new());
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
            match (serde_json::from_slice::<Value>(line), &mut self.wire) {
                (Ok(message), Wire::Prompt(read)) => read(&message, &mut events),
                (Ok(message), Wire::Chat(chat)) => chat.read(&message, &mut events, &mut replies),
                (Err(_), _) => {
                    let line = String::from_utf8_lossy(line).into_owned();
                    events.push(Event::Other(Value::String(line)));
                }
            }
        }
        self.unread.drain(..start);
        if let (Wire::Chat(chat), Mode::OneShot) = (&mut self.wire, self.mode) {
            events.retain(|event| match event {
                // Nobody answers a one-shot run.
                Event::Permission { id, .. } => {
                    replies.extend(chat.answer(id, Decision::Deny));
                    false
                }
                Event::Ended(_) => {
                    self.done_writing = true;
                    true
                }
                _ => true,
            });
        }
        events.retain(|event| match event {
            Event::Conversation(id) if id.is_empty() || self.conversation.as_ref() == Some(id) => {
                false
            }
            Event::Conversation(id) => {
                self.conversation = Some(id.clone());
                true
            }
            _ => true,
        });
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
