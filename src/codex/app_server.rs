//! Codex's app server, `codex app-server`: the JSON-RPC messages of a chat,
//! one per line.

use std::collections::HashMap;
use std::mem::take;

use serde_json::{Value, json};

use super::{Items, usage};
use crate::json::text;
use crate::{Chat, Conversation, Decision, End, Event, Limit, Permissions, Wire};

/// The arguments of a run, and how to speak with its program. What the
/// conversation is opened with goes in the opening messages, so the
/// arguments hold none of it.
pub(super) fn session(conversation: &Conversation) -> (Vec<String>, Wire) {
    let chat = Threaded {
        open: open(conversation),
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
    (vec!["app-server".to_owned()], Wire::Chat(Box::new(chat)))
}

/// The id of the request that starts the exchange.
const INITIALIZE: u64 = 0;
/// The id of the request that opens the thread.
const OPEN: u64 = 1;

/// The request that opens the thread of a conversation, new or resumed.
fn open(conversation: &Conversation) -> Value {
    let (approval, sandbox) = match conversation.permissions {
        // Codex asks before any command or change it does not know as
        // safe, and what it runs may only write in the folder.
        Permissions::Ask => ("untrusted", "workspace-write"),
        // Codex asks when it wants to go beyond the folder, and no more
        // for what stays in it.
        Permissions::Edits => ("on-request", "workspace-write"),
        Permissions::Everything => ("never", "danger-full-access"),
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

/// The decision that allows a request and what is like it from now on,
/// among the ones that Codex offers for this request: for the session, or
/// with the rule that Codex proposes for the commands of this kind. Where
/// it offers neither, the one that allows this request alone.
fn lasting(request: &Value) -> Value {
    let offered = request["availableDecisions"].as_array();
    let offered = || offered.into_iter().flatten();
    let for_the_session = offered().find(|decision| *decision == "acceptForSession");
    let with_a_rule =
        offered().find(|decision| decision.get("acceptWithExecpolicyAmendment").is_some());
    for_the_session
        .or(with_a_rule)
        .cloned()
        .unwrap_or_else(|| json!("accept"))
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
