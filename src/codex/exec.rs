//! Codex's one-shot command, `codex exec`: its arguments, and the events it
//! writes as JSON lines.

use serde_json::Value;

use super::{Items, usage};
use crate::json::text;
use crate::{Conversation, End, Event, Permissions, Wire};

/// The arguments of a run, and how to read what its program writes.
pub(super) fn session(conversation: &Conversation) -> (Vec<String>, Wire) {
    let mut items = Items::default();
    let read = move |message: &Value, events: &mut Vec<Event>| hear(&mut items, message, events);
    (arguments(conversation), Wire::Prompt(Box::new(read)))
}

fn arguments(conversation: &Conversation) -> Vec<String> {
    let mut arguments = vec!["exec".to_owned()];
    if let Some(id) = &conversation.resume {
        arguments.extend(["resume".to_owned(), id.clone()]);
    }
    arguments.extend(["--json", "--skip-git-repo-check"].map(String::from));
    // No one answers a one-shot run, so Codex asks nothing there: its
    // sandbox alone decides what the agent may do.
    arguments.push(match conversation.permissions {
        Permissions::Ask => setting("sandbox_mode", "read-only"),
        // What it runs may write in the folder, and nowhere else.
        Permissions::Edits => setting("sandbox_mode", "workspace-write"),
        Permissions::Everything => "--dangerously-bypass-approvals-and-sandbox".to_owned(),
    });
    if let Some(model) = &conversation.model {
        arguments.push(format!("--model={model}"));
    }
    if let Some(effort) = &conversation.effort {
        arguments.push(setting("model_reasoning_effort", effort));
    }
    if let Some(instructions) = &conversation.instructions {
        arguments.push(setting("developer_instructions", instructions));
    }
    // The prompt comes on the standard input.
    arguments.push("-".to_owned());
    arguments
}

/// The argument that gives one setting of Codex a text as its value.
///
/// Codex reads the value as TOML. A text of JSON is one of TOML too, but
/// for the character 127, which TOML wants escaped.
fn setting(name: &str, value: &str) -> String {
    let value = Value::from(value).to_string().replace('\x7f', "\\u007f");
    format!("--config={name}={value}")
}

/// Reads one event of the program's output.
fn hear(items: &mut Items, message: &Value, events: &mut Vec<Event>) {
    let kind = text(message, "type");
    let understood = match kind {
        "thread.started" => {
            events.push(Event::Conversation(text(message, "thread_id").to_owned()));
            true
        }
        "item.started" | "item.completed" => {
            items.hear(&message["item"], kind == "item.completed", events)
        }
        "turn.completed" => {
            events.extend([usage(&message["usage"]), Event::Ended(End::Done)]);
            true
        }
        "turn.failed" => {
            let reason = text(&message["error"], "message").to_owned();
            events.push(Event::Ended(End::Failed(reason)));
            true
        }
        _ => false,
    };
    if !understood {
        events.push(Event::Other(message.clone()));
    }
}
