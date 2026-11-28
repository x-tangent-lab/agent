//! Claude Code: the arguments of its print mode, the JSON lines it reads
//! and writes there, and the actions its tools stand for.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::json::text;
use crate::{Action, Chat, Conversation, End, Event, Limit, Needs, Setup, Usage};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    // The program renews its login at the second one.
    destinations: &[("api.anthropic.com", 443), ("platform.claude.com", 443)],
    login: ".claude/.credentials.json",
    conversations: ".claude/projects",
    no_update: &[("DISABLE_AUTOUPDATER", "1")],
};

/// The arguments of a run, and how to speak with its program.
pub(crate) fn session(conversation: &Conversation) -> Setup {
    Setup {
        arguments: arguments(conversation),
        files: Vec::new(),
        chat: Box::new(Streaming::default()),
    }
}

fn arguments(conversation: &Conversation) -> Vec<String> {
    let arguments = [
        "--print",
        "--output-format=stream-json",
        "--verbose",
        "--input-format=stream-json",
        // A rule that asks before any tool: nothing is allowed by the
        // program itself. The settings of the folder, which could allow
        // more or run hooks, are not loaded.
        r#"--settings={"permissions":{"ask":["*"]}}"#,
        "--setting-sources=user",
        "--permission-mode=default",
        // The program asks on its standard output, as it does for
        // Anthropic's own SDK.
        "--permission-prompt-tool=stdio",
    ];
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

/// The action that the use of a tool stands for, or `None` for a tool that
/// acts on nothing outside the conversation.
fn action(tool: &str, input: &Value) -> Option<Action> {
    let path = |field: &str| PathBuf::from(text(input, field));
    Some(match tool {
        "Read" => Action::Read(path("file_path")),
        "Glob" | "Grep" | "LS" => Action::Look(path("path")),
        "Edit" | "MultiEdit" | "Write" => Action::Write(vec![path("file_path")]),
        "NotebookEdit" => Action::Write(vec![path("notebook_path")]),
        "Bash" => Action::Command(text(input, "command").to_owned()),
        "WebFetch" => Action::Fetch(text(input, "url").to_owned()),
        "WebSearch" => Action::Search(text(input, "query").to_owned()),
        // Loading the description of a tool, keeping a list of what to do,
        // planning, reading the instructions of a skill, and starting or
        // stopping a subagent, whose own tools ask in their turn.
        "ToolSearch" | "TodoWrite" | "EnterPlanMode" | "ExitPlanMode" | "Skill" | "Agent"
        | "TaskStop" => return None,
        tool => match tool
            .strip_prefix("mcp__")
            .and_then(|tool| tool.split_once("__"))
        {
            Some((server, tool)) => Action::Mcp {
                server: server.to_owned(),
                tool: tool.to_owned(),
            },
            None => Action::Other(tool.to_owned()),
        },
    })
}

/// The chat of the print mode, whose input is streamed too.
#[derive(Default)]
struct Streaming {
    /// The input of each request for a permission that waits for its
    /// answer, by its id: allowing it gives that input back.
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

    fn answer(&mut self, request: &str, allow: bool) -> Vec<Value> {
        let Some(input) = self.asked.remove(request) else {
            return Vec::new();
        };
        let response = if allow {
            json!({"behavior": "allow", "updatedInput": input})
        } else {
            json!({"behavior": "deny", "message": "This action was denied."})
        };
        vec![json!({
            "type": "control_response",
            "response": {"subtype": "success", "request_id": request, "response": response},
        })]
    }

    fn busy(&self) -> bool {
        self.working > 0
    }

    fn counts_turns(&self) -> bool {
        true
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
                    let (tool, input) = (text(request, "tool_name"), &request["input"]);
                    self.asked.insert(id.to_owned(), input.clone());
                    match action(tool, input) {
                        Some(action) => events.push(Event::Permission {
                            id: id.to_owned(),
                            action,
                            tool: tool.to_owned(),
                            input: input.clone(),
                        }),
                        None => replies.extend(self.answer(id, true)),
                    }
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
    let (cached, stored) = (
        count("cache_read_input_tokens"),
        count("cache_creation_input_tokens"),
    );
    Usage {
        input: count("input_tokens") + stored + cached,
        cached,
        stored,
        output: count("output_tokens"),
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
