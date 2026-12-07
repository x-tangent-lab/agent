//! The Agent Client Protocol, in its version 1: the messages that an agent
//! which speaks it takes and writes, as JSON-RPC, one per line.
//!
//! Every such agent is spoken to in the same way, but for what the protocol
//! leaves to each of them, which an [`Agent`] holds.

use std::collections::{HashMap, HashSet};
use std::mem::take;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::json::text;
use crate::{Action, Chat, Conversation, End, Event, Needs, Setup, Usage};

/// What the protocol leaves to each agent.
pub(crate) struct Agent {
    /// What the request that opens a session holds of the agent's own,
    /// under `_meta`.
    pub meta: Option<Value>,
    /// The settings to give the session once it is open: the id of each
    /// option, and its value.
    pub settings: Vec<(&'static str, String)>,
    /// Instructions that the first message of a new conversation starts
    /// with, for an agent that has no place of its own for them.
    pub preface: Option<String>,
    /// The action that a tool call of the agent stands for, or `None` for
    /// one that acts on nothing outside the conversation.
    pub action: fn(&Value) -> Option<Action>,
}

/// What the library knows that a program needs, of which it knows nothing
/// but its protocol.
pub(crate) const NEEDS: Needs = Needs {
    destinations: &[],
    login: "",
    conversations: "",
    no_update: &[],
    elsewhere: &[],
};

/// How to speak with a program that the library knows by this protocol
/// alone. The library gives it no argument: the caller's make it speak the
/// protocol.
///
/// What the protocol has a word for is used: a model and an effort are the
/// options of a session that it names `model` and `thought_level`, which
/// an agent that has none refuses. The instructions, which it has no place
/// for, are the start of the first message. And it has no setting that
/// makes an agent ask before everything: such an agent asks for what it
/// asks for.
pub(crate) fn session(conversation: &Conversation) -> Setup {
    let mut settings = Vec::new();
    if let Some(model) = &conversation.model {
        settings.push(("model", model.clone()));
    }
    if let Some(effort) = &conversation.effort {
        settings.push(("thought_level", effort.clone()));
    }
    let agent = Agent {
        meta: None,
        settings,
        // A conversation that is resumed has had them.
        preface: (conversation.resume.is_none())
            .then(|| conversation.instructions.clone())
            .flatten(),
        action,
    };
    Setup {
        arguments: Vec::new(),
        files: Vec::new(),
        chat: chat(conversation, agent),
    }
}

/// The action that a tool call stands for, by the kind that the protocol
/// names and the places that the call gives. A call whose places or
/// command the protocol does not say is asked as what it is.
pub(crate) fn action(call: &Value) -> Option<Action> {
    let locations = call["locations"].as_array().into_iter().flatten();
    let places: Vec<PathBuf> = locations
        .map(|place| PathBuf::from(text(place, "path")))
        .collect();
    let raw = input(call);
    let other = || Action::Other(tool(call).to_owned());
    Some(match (text(call, "kind"), places.first()) {
        ("read", Some(place)) => Action::Read(place.clone()),
        ("search", Some(place)) => Action::Look(place.clone()),
        ("edit" | "delete" | "move", Some(_)) => Action::Write(places),
        // A command or a URL that no field gives is one that no rule with
        // a target covers.
        ("execute", _) => Action::Command(match &raw["command"] {
            Value::Array(words) => {
                let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
                words.join(" ")
            }
            command => command.as_str().unwrap_or_default().to_owned(),
        }),
        ("fetch", _) => Action::Fetch(text(raw, "url").to_owned()),
        ("think", _) => return None,
        _ => other(),
    })
}

/// How to speak with the program of an agent, for a conversation.
pub(crate) fn chat(conversation: &Conversation, agent: Agent) -> Box<dyn Chat + Send> {
    Box::new(Sessions {
        open: open(conversation, agent.meta),
        settings: agent.settings,
        preface: agent.preface,
        action: agent.action,
        resumed: conversation.resume.clone(),
        session: None,
        unsettled: 0,
        broken: false,
        waiting: Vec::new(),
        running: 0,
        interrupt_waits: false,
        sent: HashMap::from([(INITIALIZE, Sent::Initialize), (OPEN, Sent::Open)]),
        next: OPEN + 1,
        asked: HashMap::new(),
        said: String::new(),
        thought: String::new(),
        tools: HashSet::new(),
    })
}

/// The id of the request that starts the exchange.
const INITIALIZE: u64 = 0;

/// The request that starts the exchange.
pub(crate) fn initialize() -> Value {
    let client = json!({"name": env!("CARGO_PKG_NAME"), "version": env!("CARGO_PKG_VERSION")});
    let params = json!({"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": client});
    request(INITIALIZE, "initialize", params)
}
/// The id of the request that opens the session.
const OPEN: u64 = 1;

/// The request that opens the session of a conversation, new or resumed. It
/// names no folder: the session is in the one where the program runs.
fn open(conversation: &Conversation, meta: Option<Value>) -> Value {
    let mut params = json!({"mcpServers": []});
    if let Some(meta) = meta {
        params["_meta"] = meta;
    }
    let method = match &conversation.resume {
        Some(id) => {
            params["sessionId"] = json!(id);
            "session/resume"
        }
        None => "session/new",
    };
    request(OPEN, method, params)
}

pub(crate) fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// What a request of this side was for.
enum Sent {
    Initialize,
    Open,
    /// One setting of the session.
    Setting,
    /// A message of the caller, whose answer comes when its turn ends.
    Prompt,
}

/// The chat of one session of the protocol.
struct Sessions {
    /// The request that opens the session.
    open: Value,
    /// The settings to give the session once it is open: the id of each
    /// option, and its value.
    settings: Vec<(&'static str, String)>,
    /// What the first message is to start with, until it is sent.
    preface: Option<String>,
    /// The action that a tool call of the agent stands for.
    action: fn(&Value) -> Option<Action>,
    /// The id of the conversation that is resumed.
    resumed: Option<String>,
    /// The session, once it is open.
    session: Option<String>,
    /// How many settings the program has not taken yet. A session takes
    /// messages once this is zero.
    unsettled: usize,
    /// Whether opening or configuring the session failed: no message can
    /// ever run.
    broken: bool,
    /// The messages that wait for the session to take them.
    waiting: Vec<String>,
    /// How many messages were sent whose turn has not ended.
    running: u32,
    /// Whether an interrupt waits for the messages that wait.
    interrupt_waits: bool,
    /// The requests of this side that the program has not answered, by id.
    sent: HashMap<u64, Sent>,
    /// The id of the next request.
    next: u64,
    /// The program's requests for a permission that wait for an answer, by
    /// the text of their id: the id, and the options to choose from.
    asked: HashMap<String, (Value, Value)>,
    /// What the agent wrote and has not been given as an event yet: it
    /// comes in pieces, and nothing marks the last one.
    said: String,
    /// The same for the reasoning it shows.
    thought: String,
    /// The ids of the tool uses that started and have not ended.
    tools: HashSet<String>,
}

impl Sessions {
    /// A request of a new id.
    fn ask(&mut self, kind: Sent, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.sent.insert(id, kind);
        request(id, method, params)
    }

    /// The request for a turn with this message.
    fn prompt(&mut self, session: &str, text: &str) -> Value {
        self.running += 1;
        let text = match self.preface.take() {
            Some(preface) => format!("{preface}\n\n{text}"),
            None => text.to_owned(),
        };
        let prompt = json!([{"type": "text", "text": text}]);
        let params = json!({"sessionId": session, "prompt": prompt});
        self.ask(Sent::Prompt, "session/prompt", params)
    }

    /// Sends what waited, if the session now takes messages.
    fn release(&mut self, replies: &mut Vec<Value>) {
        let Some(session) = self.session.clone().filter(|_| self.unsettled == 0) else {
            return;
        };
        for text in take(&mut self.waiting) {
            replies.push(self.prompt(&session, &text));
        }
        if take(&mut self.interrupt_waits) {
            replies.extend(self.interrupt());
        }
    }

    /// Gives as events what the agent wrote and thought so far.
    fn flush(&mut self, events: &mut Vec<Event>) {
        if !self.thought.is_empty() {
            events.push(Event::Thinking(take(&mut self.thought)));
        }
        if !self.said.is_empty() {
            events.push(Event::Text(take(&mut self.said)));
        }
    }

    /// Reads the answer to a request of this side.
    fn hear_answer(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let sent = message["id"].as_u64().and_then(|id| self.sent.remove(&id));
        let result = &message["result"];
        match (sent, message.get("error")) {
            (Some(Sent::Initialize), None) | (None, None) => {}
            (Some(Sent::Open), None) => {
                // The answer to a resumption may leave the id out.
                let named = result["sessionId"].as_str().map(str::to_owned);
                let Some(session) = named.or_else(|| self.resumed.clone()) else {
                    self.broken = true;
                    self.waiting.clear();
                    self.interrupt_waits = false;
                    let reason = "The program opened no session.".to_owned();
                    events.push(Event::Ended(End::Failed(reason)));
                    return;
                };
                events.push(Event::Conversation(session.clone()));
                for (option, value) in take(&mut self.settings) {
                    self.unsettled += 1;
                    let params = json!({"sessionId": session, "configId": option, "value": value});
                    replies.push(self.ask(Sent::Setting, "session/set_config_option", params));
                }
                self.session = Some(session);
                self.release(replies);
            }
            (Some(Sent::Setting), None) => {
                self.unsettled -= 1;
                self.release(replies);
            }
            (Some(Sent::Prompt), None) => {
                self.ended(events);
                if result["usage"].is_object() {
                    events.push(usage(&result["usage"]));
                }
                events.push(Event::Ended(match text(result, "stopReason") {
                    "end_turn" => End::Done,
                    "cancelled" => End::Interrupted,
                    reason => End::Failed(reason.to_owned()),
                }));
            }
            (Some(sent), Some(error)) => {
                match sent {
                    Sent::Prompt => self.ended(events),
                    // A session that did not open, or is not as the caller
                    // asked, takes no message: the count of what it has
                    // not taken stays above zero.
                    Sent::Initialize | Sent::Open | Sent::Setting => {
                        self.broken = true;
                        self.waiting.clear();
                        self.interrupt_waits = false;
                    }
                }
                let reason = text(error, "message").to_owned();
                events.push(Event::Ended(End::Failed(reason)));
            }
            (None, Some(_)) => events.push(Event::Other(message.clone())),
        }
    }

    /// Closes a turn: what the agent wrote is given, and the program no
    /// longer waits for the answers it asked for during the turn.
    fn ended(&mut self, events: &mut Vec<Event>) {
        self.running = self.running.saturating_sub(1);
        self.flush(events);
        self.asked.clear();
    }

    /// Reads something the program tells.
    fn hear_news(&mut self, message: &Value, events: &mut Vec<Event>) {
        let update = match text(message, "method") {
            "session/update" => &message["params"]["update"],
            _ => &Value::Null,
        };
        let piece = text(&update["content"], "text");
        match text(update, "sessionUpdate") {
            "agent_message_chunk" => {
                if !self.thought.is_empty() {
                    self.flush(events);
                }
                self.said.push_str(piece);
            }
            "agent_thought_chunk" => {
                if !self.said.is_empty() {
                    self.flush(events);
                }
                self.thought.push_str(piece);
            }
            "tool_call" | "tool_call_update" => {
                self.flush(events);
                let id = text(update, "toolCallId");
                if self.tools.insert(id.to_owned()) {
                    events.push(Event::ToolCall {
                        id: id.to_owned(),
                        name: tool(update).to_owned(),
                        input: input(update).clone(),
                    });
                }
                let status = text(update, "status");
                if ["completed", "failed"].contains(&status) {
                    self.tools.remove(id);
                    events.push(Event::ToolResult {
                        id: id.to_owned(),
                        output: output(update),
                        failed: status == "failed",
                    });
                }
            }
            _ => events.push(Event::Other(message.clone())),
        }
    }

    /// Reads a request of the program.
    fn hear_request(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let (id, params) = (&message["id"], &message["params"]);
        if text(message, "method") == "session/request_permission" {
            self.flush(events);
            let call = &params["toolCall"];
            let Some(action) = (self.action)(call) else {
                replies.push(chosen(id, &params["options"], true));
                return;
            };
            let asked = (id.clone(), params["options"].clone());
            self.asked.insert(id.to_string(), asked);
            events.push(Event::Permission {
                id: id.to_string(),
                action,
                tool: tool(call).to_owned(),
                input: input(call).clone(),
            });
        } else {
            // Without an answer, the program would wait for ever.
            let error = json!({"code": -32601, "message": "This request is not supported."});
            replies.push(json!({"jsonrpc": "2.0", "id": id, "error": error}));
            events.push(Event::Other(message.clone()));
        }
    }
}

impl Chat for Sessions {
    fn opening(&mut self) -> Vec<Value> {
        vec![initialize(), self.open.clone()]
    }

    fn message(&mut self, text: &str) -> Vec<Value> {
        if self.broken {
            return Vec::new();
        }
        self.waiting.push(text.to_owned());
        let mut messages = Vec::new();
        self.release(&mut messages);
        messages
    }

    fn answer(&mut self, request: &str, allow: bool) -> Vec<Value> {
        match self.asked.remove(request) {
            Some((id, options)) => vec![chosen(&id, &options, allow)],
            None => Vec::new(),
        }
    }

    fn busy(&self) -> bool {
        self.running > 0 || !self.waiting.is_empty()
    }

    fn counts_turns(&self) -> bool {
        true
    }

    fn interrupt(&mut self) -> Vec<Value> {
        match &self.session {
            Some(session) if self.running > 0 => {
                let params = json!({"sessionId": session});
                vec![json!({"jsonrpc": "2.0", "method": "session/cancel", "params": params})]
            }
            // A message that waits has no turn to stop yet: the interrupt
            // waits with it.
            _ => {
                self.interrupt_waits = !self.waiting.is_empty();
                Vec::new()
            }
        }
    }

    fn read(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        match (message.get("method"), message.get("id")) {
            (Some(_), Some(_)) => self.hear_request(message, events, replies),
            (Some(_), None) => self.hear_news(message, events),
            (None, Some(_)) => self.hear_answer(message, events, replies),
            (None, None) => events.push(Event::Other(message.clone())),
        }
    }
}

/// The answer to a request for a permission: the option, among the ones
/// that the program offers, that allows it or denies it this once. One that
/// would hold from now on is never taken: the agent would keep it.
fn chosen(id: &Value, options: &Value, allow: bool) -> Value {
    let wanted = if allow { "allow_once" } else { "reject_once" };
    let mut options = options.as_array().into_iter().flatten();
    let outcome = match options.find(|option| text(option, "kind") == wanted) {
        Some(option) => json!({"outcome": "selected", "optionId": option["optionId"]}),
        None => json!({"outcome": "cancelled"}),
    };
    json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}})
}

/// The name of the tool that a tool call uses: the one Antigravity gives,
/// or what the protocol always holds.
fn tool(call: &Value) -> &str {
    let names = ["name", "kind", "title"].map(|field| text(call, field));
    names
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

/// What a tool call is given.
fn input(call: &Value) -> &Value {
    match &call["rawInput"] {
        Value::Null => &call["args"],
        input => input,
    }
}

/// What the use of a tool gave: the text it shows, or the output it kept.
fn output(update: &Value) -> String {
    let shown = update["content"].as_array().into_iter().flatten();
    let texts: Vec<&str> = shown.map(|part| text(&part["content"], "text")).collect();
    if texts.is_empty() {
        text(&update["rawOutput"], "output").to_owned()
    } else {
        texts.join("\n")
    }
}

/// The tokens that a turn used. The protocol counts the reasoning apart
/// from the rest of what the agent wrote.
fn usage(counts: &Value) -> Event {
    let count = |field: &str| counts[field].as_u64().unwrap_or(0);
    let (cached, stored) = (count("cachedReadTokens"), count("cachedWriteTokens"));
    Event::Usage(Usage {
        input: count("inputTokens") + cached + stored,
        cached,
        stored,
        output: count("outputTokens") + count("thoughtTokens"),
    })
}
