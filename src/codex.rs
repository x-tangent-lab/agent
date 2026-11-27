//! Codex: its app server, `codex app-server`, and the JSON-RPC messages of
//! a chat there, one per line.

use std::collections::{HashMap, HashSet};
use std::mem::take;

use serde_json::{Value, json};

use crate::json::text;
use crate::{
    Chat, Conversation, Counts, Decision, End, Event, Limit, Mode, Needs, Permissions, Usage,
};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    destinations: &[("chatgpt.com", 443)],
    login: ".codex/auth.json",
    conversations: ".codex/sessions",
    // Codex has no variable for this.
    no_update: &[],
};

/// The arguments of a run, and how to speak with its program. What the
/// conversation is opened with goes in the opening messages, so the
/// arguments hold none of it.
pub(crate) fn session(
    mode: Mode,
    conversation: &Conversation,
) -> (Vec<String>, Box<dyn Chat + Send>) {
    let chat = Threaded {
        open: open(mode, conversation),
        thread: None,
        turn: None,
        waiting: Vec::new(),
        coming: 0,
        interrupt_waits: false,
        sent: HashMap::new(),
        next: OPEN + 1,
        asked: HashMap::new(),
        items: Items::default(),
    };
    (vec!["app-server".to_owned()], Box::new(chat))
}

/// The id of the request that starts the exchange.
const INITIALIZE: u64 = 0;
/// The id of the request that opens the thread.
const OPEN: u64 = 1;

/// The request that opens the thread of a conversation, new or resumed.
fn open(mode: Mode, conversation: &Conversation) -> Value {
    let (approval, sandbox) = match (mode, conversation.permissions) {
        // Codex asks before any command or change it does not know as
        // safe, and what it runs may only write in the folder.
        (Mode::Chat, Permissions::Ask) => ("untrusted", "workspace-write"),
        // Codex asks when it wants to go beyond the folder, and no more
        // for what stays in it.
        (Mode::Chat, Permissions::Edits) => ("on-request", "workspace-write"),
        // No one answers a one-shot run, so Codex asks nothing there: its
        // sandbox alone decides what the agent may do. What it runs may
        // write nothing.
        (Mode::OneShot, Permissions::Ask) => ("never", "read-only"),
        // What it runs may write in the folder, and nowhere else.
        (Mode::OneShot, Permissions::Edits) => ("never", "workspace-write"),
        (_, Permissions::Everything) => ("never", "danger-full-access"),
    };
    let mut params = json!({"approvalPolicy": approval, "sandbox": sandbox});
    if let Some(instructions) = &conversation.instructions {
        params["developerInstructions"] = json!(instructions);
    }
    if let Some(model) = &conversation.model {
        params["model"] = json!(model);
    }
    if let Some(effort) = &conversation.effort {
        params["config"] = json!({"model_reasoning_effort": effort});
    }
    let method = match &conversation.resume {
        Some(id) => {
            // The turns of before are the caller's to keep, not Codex's to
            // send again.
            params["threadId"] = json!(id);
            params["excludeTurns"] = json!(true);
            "thread/resume"
        }
        None => "thread/start",
    };
    json!({"id": OPEN, "method": method, "params": params})
}

/// What a request of this side was for, when its answer matters.
enum Sent {
    Initialize,
    Open,
    Turn,
}

/// The chat of one thread of the app server.
struct Threaded {
    /// The request that opens the thread.
    open: Value,
    /// The thread, once it is open.
    thread: Option<String>,
    /// The turn that runs.
    turn: Option<String>,
    /// The messages that wait for the thread to open.
    waiting: Vec<String>,
    /// How many messages were taken whose turn has not started.
    coming: u32,
    /// Whether an interrupt waits for a turn to start.
    interrupt_waits: bool,
    /// The requests of this side whose answer matters, by id.
    sent: HashMap<u64, Sent>,
    /// The id of the next request.
    next: u64,
    /// The server's requests for a permission that wait for an answer, by
    /// the text of their id: the id, the method and the parameters.
    asked: HashMap<String, (Value, String, Value)>,
    items: Items,
}

impl Threaded {
    /// The request for a turn with this message.
    fn turn_start(&mut self, thread: &str, text: &str) -> Value {
        let id = self.request(Some(Sent::Turn));
        let input = json!([{"type": "text", "text": text, "text_elements": []}]);
        json!({"id": id, "method": "turn/start", "params": {"threadId": thread, "input": input}})
    }

    /// The id of a new request.
    fn request(&mut self, kind: Option<Sent>) -> u64 {
        let id = self.next;
        self.next += 1;
        if let Some(kind) = kind {
            self.sent.insert(id, kind);
        }
        id
    }

    /// Reads the answer to a request of this side.
    fn hear_answer(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let sent = message["id"].as_u64().and_then(|id| self.sent.remove(&id));
        let failed = message.get("error").is_some();
        let thread = message["result"]["thread"]["id"].as_str();
        match (sent, thread) {
            (Some(Sent::Open), Some(thread)) if !failed => {
                self.thread = Some(thread.to_owned());
                events.push(Event::Conversation(thread.to_owned()));
                for text in take(&mut self.waiting) {
                    replies.push(self.turn_start(thread, &text));
                }
            }
            // The request was taken, and there is nothing more to it.
            (Some(Sent::Initialize | Sent::Turn), _) | (None, _) if !failed => {}
            // No turn comes from a request that failed, nor from a thread
            // that did not open.
            (Some(sent), _) => {
                match sent {
                    Sent::Turn => self.coming = self.coming.saturating_sub(1),
                    Sent::Initialize | Sent::Open => {
                        self.coming = 0;
                        self.waiting.clear();
                    }
                }
                self.interrupt_waits &= self.coming > 0;
                let reason = text(&message["error"], "message").to_owned();
                events.push(Event::Ended(End::Failed(reason)));
            }
            (None, _) => events.push(Event::Other(message.clone())),
        }
    }

    /// Reads something the server tells.
    fn hear_news(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let params = &message["params"];
        let method = text(message, "method");
        let understood = match method {
            "turn/started" => {
                self.turn = Some(text(&params["turn"], "id").to_owned());
                self.coming = self.coming.saturating_sub(1);
                if take(&mut self.interrupt_waits) {
                    replies.extend(self.interrupt());
                }
                true
            }
            "turn/completed" => {
                self.turn = None;
                let turn = &params["turn"];
                events.push(Event::Ended(match text(turn, "status") {
                    "completed" => End::Done,
                    "interrupted" => End::Interrupted,
                    _ => End::Failed(text(&turn["error"], "message").to_owned()),
                }));
                true
            }
            "item/started" | "item/completed" => {
                let complete = method == "item/completed";
                self.items.hear(&params["item"], complete, events)
            }
            "thread/tokenUsage/updated" => {
                events.push(usage(&params["tokenUsage"]["total"]));
                true
            }
            "account/rateLimits/updated" => {
                let limits = limits(&params["rateLimits"]);
                let any = !limits.is_empty();
                if any {
                    events.push(Event::Limits(limits));
                }
                any
            }
            // The server no longer waits for this answer.
            "serverRequest/resolved" => {
                self.asked.remove(&params["requestId"].to_string());
                false
            }
            _ => false,
        };
        if !understood {
            events.push(Event::Other(message.clone()));
        }
    }

    /// Reads a request of the server.
    fn hear_request(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let (id, method) = (&message["id"], text(message, "method"));
        let tool = method
            .strip_prefix("item/")
            .and_then(|method| method.strip_suffix("/requestApproval"));
        match tool {
            Some(tool) => {
                let request = (id.clone(), method.to_owned(), message["params"].clone());
                self.asked.insert(id.to_string(), request);
                events.push(Event::Permission {
                    id: id.to_string(),
                    tool: tool.to_owned(),
                    input: message["params"].clone(),
                });
            }
            None => {
                // Without an answer, the server would wait for ever.
                let error = json!({"code": -32601, "message": "This request is not supported."});
                replies.push(json!({"id": id, "error": error}));
                events.push(Event::Other(message.clone()));
            }
        }
    }
}

/// The decision that allows a request and what is like it for the rest of
/// the session, when Codex offers it for this request. Otherwise the one
/// that allows this request alone.
///
/// Codex may also offer to allow with a rule for the commands of this
/// kind. That rule is written to the settings of Codex, where it outlasts
/// the program, so it is never taken.
fn lasting(request: &Value) -> &'static str {
    let offered = request["availableDecisions"].as_array();
    let for_the_session = |decision: &Value| *decision == "acceptForSession";
    if offered.into_iter().flatten().any(for_the_session) {
        "acceptForSession"
    } else {
        "accept"
    }
}

impl Chat for Threaded {
    fn opening(&mut self) -> Vec<Value> {
        self.sent.insert(INITIALIZE, Sent::Initialize);
        self.sent.insert(OPEN, Sent::Open);
        let client = json!({
            "name": env!("CARGO_PKG_NAME"),
            "title": null,
            "version": env!("CARGO_PKG_VERSION"),
        });
        let initialize = json!({"clientInfo": client, "capabilities": null});
        vec![
            json!({"id": INITIALIZE, "method": "initialize", "params": initialize}),
            json!({"method": "initialized"}),
            self.open.clone(),
        ]
    }

    fn message(&mut self, text: &str) -> Vec<Value> {
        self.coming += 1;
        match self.thread.clone() {
            Some(thread) => vec![self.turn_start(&thread, text)],
            None => {
                self.waiting.push(text.to_owned());
                Vec::new()
            }
        }
    }

    fn answer(&mut self, request: &str, decision: Decision) -> Vec<Value> {
        let Some((id, method, params)) = self.asked.remove(request) else {
            return Vec::new();
        };
        let result = match (method.as_str(), decision) {
            // The agent asks for permissions that last, and gets them for
            // the turn, or none.
            ("item/permissions/requestApproval", decision) => {
                let granted = match decision {
                    Decision::Allow | Decision::AllowAlways => params["permissions"].clone(),
                    Decision::Deny => json!({}),
                };
                json!({"permissions": granted, "scope": "turn"})
            }
            (_, Decision::Allow) => json!({"decision": "accept"}),
            (_, Decision::AllowAlways) => json!({"decision": lasting(&params)}),
            (_, Decision::Deny) => json!({"decision": "decline"}),
        };
        vec![json!({"id": id, "result": result})]
    }

    fn busy(&self) -> bool {
        self.coming > 0 || self.turn.is_some()
    }

    fn interrupt(&mut self) -> Vec<Value> {
        match (&self.thread, &self.turn) {
            (Some(thread), Some(turn)) => {
                let params = json!({"threadId": thread, "turnId": turn});
                let id = self.request(None);
                vec![json!({"id": id, "method": "turn/interrupt", "params": params})]
            }
            // Codex interrupts a turn by its id, which comes when the turn
            // starts: the interrupt waits until then.
            _ => {
                self.interrupt_waits = self.coming > 0;
                Vec::new()
            }
        }
    }

    fn read(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        match (message.get("method"), message.get("id")) {
            (Some(_), Some(_)) => self.hear_request(message, events, replies),
            (Some(_), None) => self.hear_news(message, events, replies),
            (None, Some(_)) => self.hear_answer(message, events, replies),
            (None, None) => events.push(Event::Other(message.clone())),
        }
    }
}

/// The kinds of item that are the use of a tool.
const TOOLS: [&str; 3] = ["commandExecution", "fileChange", "mcpToolCall"];

/// The items of a conversation: what the agent says and does in a turn.
#[derive(Default)]
struct Items {
    /// The ids of the tool uses that started and have not ended.
    started: HashSet<String>,
}

impl Items {
    /// Reads an item that starts, or one that is complete. Returns `false`
    /// for an item that has no meaning as an event.
    fn hear(&mut self, item: &Value, complete: bool, events: &mut Vec<Event>) -> bool {
        let id = text(item, "id");
        match text(item, "type") {
            // The caller's own message, told back.
            "userMessage" => {}
            "agentMessage" => {
                if complete {
                    events.push(Event::Text(text(item, "text").to_owned()));
                }
            }
            "reasoning" => {
                let shown = reasoning(item);
                if complete && !shown.is_empty() {
                    events.push(Event::Thinking(shown));
                }
            }
            kind => {
                if !TOOLS.contains(&kind) {
                    return false;
                }
                // Some tool uses are only told once complete.
                let told = if complete {
                    self.started.remove(id)
                } else {
                    !self.started.insert(id.to_owned())
                };
                if !told {
                    events.push(Event::ToolCall {
                        id: id.to_owned(),
                        name: kind.to_owned(),
                        input: item.clone(),
                    });
                }
                if complete {
                    events.push(Event::ToolResult {
                        id: id.to_owned(),
                        output: output(item),
                        failed: failed(item),
                    });
                }
            }
        }
        true
    }
}

/// The reasoning an item shows: a text, or the parts of a summary.
fn reasoning(item: &Value) -> String {
    let parts: Vec<&str> = item["summary"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if parts.is_empty() {
        text(item, "text").to_owned()
    } else {
        parts.join("\n\n")
    }
}

/// What the use of a tool gave: the output of a command, or the result or
/// the error of another tool.
fn output(item: &Value) -> String {
    if let Some(output) = item["aggregatedOutput"].as_str() {
        return output.to_owned();
    }
    match (&item["error"], &item["result"]) {
        (Value::Null, Value::Null) => String::new(),
        (Value::Null, result) => result.to_string(),
        (error, _) => match error["message"].as_str() {
            Some(message) => message.to_owned(),
            None => error.to_string(),
        },
    }
}

/// Whether the use of a tool failed, or was refused.
fn failed(item: &Value) -> bool {
    let code = item["exitCode"].as_i64();
    text(item, "status") != "completed" || code.is_some_and(|code| code != 0)
}

/// The tokens that the conversation used so far.
fn usage(counts: &Value) -> Event {
    let count = |field: &str| counts[field].as_u64().unwrap_or(0);
    Event::Usage(Usage {
        counts: Counts::Conversation,
        input: count("inputTokens"),
        cached: count("cachedInputTokens"),
        output: count("outputTokens"),
    })
}

/// The limits of the plan that the server reports.
fn limits(reported: &Value) -> Vec<Limit> {
    let limit = |window: &Value| {
        Some(Limit {
            window_minutes: window["windowDurationMins"].as_u64(),
            used: window["usedPercent"].as_f64()? / 100.0,
            resets_at: window["resetsAt"].as_u64()?,
        })
    };
    let windows = [&reported["primary"], &reported["secondary"]];
    windows.into_iter().filter_map(limit).collect()
}
