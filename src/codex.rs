//! Codex: what its one-shot command and its app server have in common, which
//! is the items of a turn and the count of its tokens. The two spell their
//! fields differently, and both spellings are read here.

mod app_server;
mod exec;

use std::collections::HashSet;

use serde_json::Value;

use crate::json::text;
use crate::{Conversation, Counts, Event, Mode, Needs, Usage, Wire};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    destinations: &[("chatgpt.com", 443)],
    login: ".codex/auth.json",
    conversations: ".codex/sessions",
    // Codex has no variable for this.
    no_update: &[],
};

/// The arguments of a run, and how to speak with its program.
pub(crate) fn session(mode: Mode, conversation: &Conversation) -> (Vec<String>, Wire) {
    match mode {
        Mode::OneShot => exec::session(conversation),
        Mode::Chat => app_server::session(conversation),
    }
}

/// The kinds of item that are the use of a tool, under the name the app
/// server gives each, then the name the one-shot command gives it.
const TOOLS: [[&str; 2]; 3] = [
    ["commandExecution", "command_execution"],
    ["fileChange", "file_change"],
    ["mcpToolCall", "mcp_tool_call"],
];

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
            "agentMessage" | "agent_message" => {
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
                let Some([name, _]) = TOOLS.iter().find(|names| names.contains(&kind)) else {
                    return false;
                };
                // Some tool uses are only told once complete.
                let told = if complete {
                    self.started.remove(id)
                } else {
                    !self.started.insert(id.to_owned())
                };
                if !told {
                    events.push(Event::ToolCall {
                        id: id.to_owned(),
                        name: (*name).to_owned(),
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
    let command = ["aggregatedOutput", "aggregated_output"];
    if let Some(output) = command.iter().find_map(|field| item[field].as_str()) {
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
    let code = ["exitCode", "exit_code"];
    let code = code.iter().find_map(|field| item[field].as_i64());
    text(item, "status") != "completed" || code.is_some_and(|code| code != 0)
}

/// The tokens that the conversation used so far.
fn usage(counts: &Value) -> Event {
    let count = |fields: [&str; 2]| {
        let counted = fields.iter().find_map(|field| counts[field].as_u64());
        counted.unwrap_or(0)
    };
    Event::Usage(Usage {
        counts: Counts::Conversation,
        input: count(["inputTokens", "input_tokens"]),
        cached: count(["cachedInputTokens", "cached_input_tokens"]),
        output: count(["outputTokens", "output_tokens"]),
        cost: None,
    })
}
