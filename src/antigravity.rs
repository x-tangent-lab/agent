//! Antigravity: the arguments of `agy acp`, where it speaks the Agent Client
//! Protocol, the files of its home folder that set it to ask, and what it
//! has of its own there.

use std::path::PathBuf;

use serde_json::{Value, json};

use crate::account::{self, Heard, Way};
use crate::acp::{self, Agent};
use crate::json::text;
use crate::{Action, Conversation, Limit, Needs, Operation, Outcome, Setup};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    // The program renews its login at the second one each time it starts,
    // and reads the limits of the plan at the third.
    destinations: &[
        ("daily-cloudcode-pa.googleapis.com", 443),
        ("oauth2.googleapis.com", 443),
        ("www.googleapis.com", 443),
    ],
    login: ".gemini/antigravity-cli/antigravity-oauth-token",
    conversations: ".gemini/antigravity-cli/conversations",
    no_update: &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
    elsewhere: &[],
};

/// The arguments of a run, the files of its home folder, and how to speak
/// with its program.
///
/// A one-shot run goes over this protocol too. Antigravity has another form
/// for one prompt, `agy --print`, which takes no instructions for the agent.
pub(crate) fn session(conversation: &Conversation) -> Setup {
    // The mode in which Antigravity asks before edits and commands. A user
    // may have saved another one as the mode sessions start in.
    let mut settings = vec![("mode", "default".to_owned())];
    if let Some(model) = &conversation.model {
        settings.push(("model", model.clone()));
    }
    if let Some(effort) = &conversation.effort {
        settings.push(("thought_level", effort.clone()));
    }
    // Antigravity takes the instructions in a field of its own.
    let instructions = conversation.instructions.as_ref();
    let meta = instructions
        .map(|instructions| json!({"antigravity": {"systemPrompt": {"append": instructions}}}));
    let agent = Agent {
        meta,
        settings,
        // Its instructions are set above, as its own.
        preface: None,
        action,
    };
    Setup {
        arguments: vec!["acp".to_owned()],
        files: files(conversation.permissions.search()),
        chat: acp::chat(conversation, agent),
    }
}

/// The arguments that open its screen for a conversation. It has no place
/// there for instructions or for an effort.
pub(crate) fn screen(conversation: &Conversation) -> Result<Vec<String>, String> {
    if conversation.instructions.is_some() || conversation.effort.is_some() {
        return Err("Antigravity's screen takes no instructions and no effort".into());
    }
    let options = [
        ("--model", &conversation.model),
        ("--conversation", &conversation.resume),
    ];
    let given = options
        .into_iter()
        .filter_map(|(option, value)| Some((option, value.as_ref()?)));
    Ok(given
        .map(|(option, value)| format!("{option}={value}"))
        .collect())
}

/// The files that set Antigravity to ask before every action, which it
/// reads from its home folder alone. It never asks before a search of the
/// web: a hook stops each one, unless the agent may search.
fn files(search: bool) -> Vec<(PathBuf, Vec<u8>)> {
    let settings = json!({"toolPermission": "strict"});
    let denied = json!({"decision": "deny", "reason": "Searching the web is not allowed."});
    let hook = json!({"type": "command", "command": format!("echo '{denied}'")});
    let stop = json!({"PreToolUse": [{"matcher": "search_web", "hooks": [hook]}]});
    let hooks = if search {
        json!({})
    } else {
        json!({ "no-web-search": stop })
    };
    let file = |path: &str, content: Value| (PathBuf::from(path), content.to_string().into_bytes());
    vec![
        file(".gemini/antigravity-cli/settings.json", settings),
        file(".gemini/config/hooks.json", hooks),
    ]
}

/// The action that a tool call stands for, by the name and the input that
/// Antigravity gives it, or by what the protocol names for a tool it does
/// not know. `None` for a tool that acts on nothing outside the
/// conversation.
fn action(call: &Value) -> Option<Action> {
    let input = &call["rawInput"];
    let given = |fields: &[&str]| {
        let mut given = fields.iter().map(|field| text(input, field));
        given.find(|value| !value.is_empty()).map(str::to_owned)
    };
    let path = |fields: &[&str]| given(fields).map(PathBuf::from);
    let known = match text(call, "name") {
        "read_file" | "view_file" => path(&["Path", "AbsolutePath"]).map(Action::Read),
        "list_dir" | "grep_search" | "find_by_name" => {
            path(&["DirectoryPath", "SearchPath", "SearchDirectory"]).map(Action::Look)
        }
        "write_file" | "write_to_file" | "replace_file_content" | "multi_replace_file_content" => {
            path(&["TargetFile", "Path"]).map(|path| Action::Write(vec![path]))
        }
        "run_command" => given(&["CommandLine"]).map(Action::Command),
        "read_url" | "read_url_content" => given(&["Url"]).map(Action::Fetch),
        "search_web" => Some(Action::Search(text(input, "query").to_owned())),
        // Seeing what was granted, and subagents, whose own tools ask in
        // their turn.
        "list_permissions" | "invoke_subagent" | "manage_subagents" | "send_message" => {
            return None;
        }
        _ => None,
    };
    known.or_else(|| acp::action(call))
}

/// The id of the request that signs out.
const LOGOUT: u64 = 1;

/// How Antigravity does an errand on the account of its home folder. A
/// sign-in shows a code on the page, which goes back to its program, and a
/// sign-out is the one of the protocol.
pub(crate) fn errand(operation: Operation) -> Way {
    let way = |arguments: &[&str], opening, outcome| Way {
        arguments: arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect(),
        opening,
        typed: false,
        outcome,
    };
    match operation {
        Operation::SignIn => way(&["acp", "--login"], Vec::new(), account::signed_in),
        // A report in text, the one form that it has.
        Operation::Read => way(&["--print", "/usage"], Vec::new(), read_account),
        Operation::SignOut => {
            let logout = acp::request(LOGOUT, "logout", json!({}));
            way(&["acp"], vec![acp::initialize(), logout], signed_out)
        }
    }
}

/// The outcome of a sign-out, by the answer to the request.
fn signed_out(heard: &Heard, _: bool) -> Result<Outcome, String> {
    heard.answer(LOGOUT).map(|_| Outcome::SignedOut)
}

/// The account, from the report of the usage of its plan: one line for
/// each limit. For a home that is signed out, the program says that it
/// needs a sign-in instead: at once, when its input is closed.
fn read_account(heard: &Heard, _: bool) -> Result<Outcome, String> {
    let limits: Vec<Limit> = heard.lines.iter().filter_map(|line| limit(line)).collect();
    let asked = |line: &String| line.to_lowercase().contains("authentication required");
    match limits.is_empty() {
        false => Ok(Outcome::Limits(limits)),
        true if heard.lines.iter().any(asked) => Ok(Outcome::SignedOut),
        true => Err(heard.reason()),
    }
}

/// One limit of the plan, from its line: the models it covers, its window,
/// the share of it that remains, and when it starts again.
fn limit(line: &str) -> Option<Limit> {
    let [covers, window, remaining, resets] = line.split('\t').collect::<Vec<_>>()[..] else {
        return None;
    };
    let remaining: f64 = remaining.strip_suffix('%')?.parse().ok()?;
    Some(Limit {
        covers: Some(covers.to_owned()),
        window_minutes: match window {
            _ if window.starts_with("Weekly") => Some(7 * 24 * 60),
            _ if window.starts_with("Five Hour") => Some(5 * 60),
            _ => None,
        },
        used: (100.0 - remaining) / 100.0,
        // A window that has not started has no end yet: it says 1970.
        resets_at: account::seconds(resets).filter(|seconds| *seconds > 0),
    })
}
