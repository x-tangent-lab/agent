//! Claude Code: the arguments of its print mode, and the JSON lines it
//! reads and writes there.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::json::text;
use crate::{
    Chat, Conversation, Counts, Decision, End, Event, Limit, Mode, Needs, Permissions, Usage, Wire,
};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    destinations: &[("api.anthropic.com", 443)],
    login: ".claude/.credentials.json",
    no_update: &[("DISABLE_AUTOUPDATER", "1")],
};

/// The arguments of a run, and how to speak with its program.
pub(crate) fn session(mode: Mode, conversation: &Conversation) -> (Vec<String>, Wire) {
    let wire = match mode {
        Mode::OneShot => {
            let read = |message: &Value, events: &mut Vec<Event>| hear(message, false, events);
            Wire::Prompt(Box::new(read))
        }
        Mode::Chat => Wire::Chat(Box::new(Streaming::default())),
    };
    (arguments(mode, conversation), wire)
}

fn arguments(mode: Mode, conversation: &Conversation) -> Vec<String> {
    let mut arguments = vec!["--print", "--output-format=stream-json", "--verbose"];
    if mode == Mode::Chat {
        arguments.push("--input-format=stream-json");
    }
    match (conversation.permissions, mode) {
        (Permissions::Everything, _) => arguments.push("--dangerously-skip-permissions"),
        (Permissions::Ask, Mode::OneShot) => arguments.push("--permission-mode=default"),
        // The program asks on its standard output, as it does for
        // Anthropic's own SDK.
        (Permissions::Ask, Mode::Chat) => {
            arguments.extend([
                "--permission-mode=default",
                "--permission-prompt-tool=stdio",
            ]);
        }
    }
    let mut arguments: Vec<String> = arguments.into_iter().map(String::from).collect();
    let options = [
        ("--resume", &conversation.resume),
        ("--append-system-prompt", &conversation.instructions),
        ("--model", &conversation.model),
        ("--effort", &conversation.effort),
    ];
    for (option, value) in options {
        if let Some(value) = value {
            arguments.push(format!("{option}={value}"));
        }
    }
    arguments
}

/// The chat of the print mode, when its input is streamed too.
#[derive(Default)]
struct Streaming {
    /// The input of each tool use that waits for a permission, by the id
    /// of its request: allowing it gives the input back.
    asked: HashMap<String, Value>,
    /// How many messages were sent whose turn has not ended.
    working: u32,
    /// Whether the turn that runs was interrupted.
    interrupted: bool,
    /// How many interrupts were sent: each request needs an id of its own.
    interrupts: u64,
}

impl Chat for Streaming {
    fn opening(&mut self) -> Vec<Value> {
        Vec::new()
    }

    fn message(&mut self, text: &str) -> Vec<Value> {
        self.working += 1;
        let content = json!([{"type": "text", "text": text}]);
        vec![json!({"type": "user", "message": {"role": "user", "content": content}})]
    }

    fn answer(&mut self, request: &str, decision: Decision) -> Vec<Value> {
        let Some(input) = self.asked.remove(request) else {
            return Vec::new();
        };
        let response = match decision {
            Decision::Allow => json!({"behavior": "allow", "updatedInput": input}),
            Decision::Deny => json!({"behavior": "deny", "message": "This action was denied."}),
        };
        vec![json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": request, "response": response},
        })]
    }

    fn interrupt(&mut self) -> Vec<Value> {
        self.interrupted = self.working > 0;
        self.interrupts += 1;
        vec![json!({
            "type": "control_request",
            "request_id": format!("interrupt-{}", self.interrupts),
            "request": {"subtype": "interrupt"},
        })]
    }

    fn read(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let id = text(message, "request_id");
        match text(message, "type") {
            "control_request" => {
                let request = &message["request"];
                if text(request, "subtype") == "can_use_tool" {
                    self.asked.insert(id.to_owned(), request["input"].clone());
                    events.push(Event::Permission {
                        id: id.to_owned(),
                        tool: text(request, "tool_name").to_owned(),
                        input: request["input"].clone(),
                    });
                } else {
                    // Without an answer, the program would wait for ever.
                    let response = json!({
                        "subtype": "error",
                        "request_id": id,
                        "error": "This request is not supported.",
                    });
                    replies.push(json!({"type": "control_response", "response": response}));
                    events.push(Event::Other(message.clone()));
                }
            }
            // The program no longer waits for this answer.
            "control_cancel_request" => {
                self.asked.remove(id);
                events.push(Event::Other(message.clone()));
            }
            kind => {
                hear(message, self.interrupted, events);
                if kind == "result" {
                    self.working = self.working.saturating_sub(1);
                    self.interrupted = false;
                }
            }
        }
    }
}

/// Reads one message of the program's output. `interrupted` says whether
/// the caller interrupted the turn it belongs to.
fn hear(message: &Value, interrupted: bool, events: &mut Vec<Event>) {
    let blocks = || {
        message["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
    };
    match text(message, "type") {
        "system" if text(message, "subtype") == "init" => {
            events.push(Event::Conversation(text(message, "session_id").to_owned()));
        }
        "assistant" => {
            for block in blocks() {
                match text(block, "type") {
                    "text" => events.push(Event::Text(text(block, "text").to_owned())),
                    // A block may hold a signature and no reasoning to show.
                    "thinking" if !text(block, "thinking").is_empty() => {
                        events.push(Event::Thinking(text(block, "thinking").to_owned()));
                    }
                    "tool_use" => events.push(Event::ToolCall {
                        id: text(block, "id").to_owned(),
                        name: text(block, "name").to_owned(),
                        input: block["input"].clone(),
                    }),
                    _ => {}
                }
            }
        }
        "user" => {
            for block in blocks().filter(|block| text(block, "type") == "tool_result") {
                events.push(Event::ToolResult {
                    id: text(block, "tool_use_id").to_owned(),
                    output: output(&block["content"]),
                    failed: block["is_error"].as_bool().unwrap_or(false),
                });
            }
        }
        "rate_limit_event" => match limits(&message["rate_limit_info"]["unifiedWindows"]) {
            Some(limits) => events.push(Event::Limits(limits)),
            None => events.push(Event::Other(message.clone())),
        },
        "result" => {
            events.push(Event::Usage(usage(message)));
            let failed = message["is_error"].as_bool().unwrap_or(false)
                || text(message, "subtype") != "success";
            events.push(Event::Ended(match (failed, interrupted) {
                (false, _) => End::Done,
                (true, true) => End::Interrupted,
                (true, false) => End::Failed(
                    // The reason is in `result`, and in `subtype` without one.
                    [text(message, "result"), text(message, "subtype")]
                        .into_iter()
                        .find(|reason| !reason.is_empty())
                        .unwrap_or_default()
                        .to_owned(),
                ),
            }));
        }
        _ => events.push(Event::Other(message.clone())),
    }
}

/// The text of a tool's result, which is a text or a list of blocks.
fn output(content: &Value) -> String {
    match content {
        Value::String(output) => output.clone(),
        Value::Array(blocks) => {
            let texts: Vec<&str> = blocks.iter().map(|block| text(block, "text")).collect();
            texts.join("\n")
        }
        _ => String::new(),
    }
}

/// What a result says its turn used.
fn usage(result: &Value) -> Usage {
    let count = |field: &str| result["usage"][field].as_u64().unwrap_or(0);
    let cached = count("cache_read_input_tokens");
    // `total_cost_usd` counts earlier turns as well, so the cost of this
    // turn is the sum over the models it used.
    let cost = result["model_usage_since_last_result"]
        .as_object()
        .map(|models| {
            let costs = models
                .values()
                .filter_map(|model| model["costUSD"].as_f64());
            costs.sum::<f64>()
        });
    Usage {
        counts: Counts::Turn,
        input: count("input_tokens") + count("cache_creation_input_tokens") + cached,
        cached,
        output: count("output_tokens"),
        cost,
    }
}

/// The limits of the plan, or `None` when `windows` holds none.
fn limits(windows: &Value) -> Option<Vec<Limit>> {
    let limits: Vec<Limit> = windows
        .as_object()?
        .iter()
        .filter_map(|(name, window)| {
            Some(Limit {
                window_minutes: match name.as_str() {
                    "five_hour" => Some(5 * 60),
                    "seven_day" => Some(7 * 24 * 60),
                    _ => None,
                },
                used: window["utilization"].as_f64()?,
                resets_at: window["resetsAt"].as_u64()?,
            })
        })
        .collect();
    (!limits.is_empty()).then_some(limits)
}
