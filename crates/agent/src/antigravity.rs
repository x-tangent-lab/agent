//! Antigravity: `agy acp`, the files of its home folder that set it to ask,
//! the JSON-RPC messages of a chat there, and the actions its tools stand for.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::mem::take;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::account::{self, Heard, Way};
use crate::json::text;
use crate::{
    Action, Chat, Content, Context, Conversation, Diff, End, Event, Limit, McpServer, Message,
    Needs, Operation, Outcome, Permissions, Plan, Question, QuestionOption, Setup, Step, Usage,
    classify_failure, step_status,
};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    // The program renews its login at the second one each time it starts,
    // and reads the limits of the plan at the third.
    destinations: &[
        ("daily-cloudcode-pa.googleapis.com", 443),
        ("oauth2.googleapis.com", 443),
        ("www.googleapis.com", 443),
    ],
    api_destinations: &[("generativelanguage.googleapis.com", 443)],
    api_key_env: &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
    login: ".gemini/antigravity-cli/antigravity-oauth-token",
    conversations: ".gemini/antigravity-cli/conversations",
    settings: &[
        ".gemini/antigravity-cli/settings.json",
        ".gemini/config/config.json",
        ".gemini/config/hooks.json",
        ".gemini/config/mcp_config.json",
    ],
    state_paths: &[
        ".gemini/antigravity-cli/conversations",
        ".gemini/antigravity-cli/conversation_summaries.db",
        ".gemini/antigravity-cli/brain",
        ".gemini/antigravity-cli/annotations",
        ".gemini/antigravity-cli/cache",
        ".gemini/antigravity-cli/crashes",
        ".gemini/antigravity-cli/daemon",
        ".gemini/antigravity-cli/history.jsonl",
        ".gemini/antigravity-cli/implicit",
        ".gemini/antigravity-cli/log",
        ".gemini/antigravity-cli/persistent_terminals",
        ".gemini/antigravity-cli/presence",
        ".gemini/antigravity-cli/updater",
        ".gemini/config/projects",
    ],
    no_update: &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
    // Clearing the session bus keeps an isolated home folder from reading or
    // writing the desktop keyring shared across homes.
    elsewhere: &["DBUS_SESSION_BUS_ADDRESS"],
};

/// The arguments of a run, the files of its home folder, and how to speak
/// with its program.
///
/// A one-shot run goes over `agy acp` too. Antigravity has another form for
/// one prompt, `agy --print`, which takes no instructions for the agent.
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
    let mut mcp_servers: Vec<String> = conversation.mcp_servers.keys().cloned().collect();
    mcp_servers.sort_by_key(|name| std::cmp::Reverse(name.len()));
    let chat = Box::new(Sessions {
        open: open(conversation),
        mcp_servers,
        subagents: conversation.permissions.subagents(),
        settings,
        resuming: conversation.resume.is_some(),
        resumed: (!conversation.fork)
            .then(|| conversation.resume.clone())
            .flatten(),
        session: None,
        unsettled: 0,
        broken: false,
        waiting: Vec::new(),
        running: 0,
        interrupt_waits: false,
        sent: HashMap::from([(INITIALIZE, Sent::Initialize), (OPEN, Sent::Open)]),
        next: OPEN + 1,
        asked: HashMap::new(),
        questions: HashMap::new(),
        said: String::new(),
        thought: String::new(),
        tools: HashSet::new(),
    });
    Setup {
        arguments: vec!["acp".to_owned()],
        files: files(&conversation.permissions),
        chat,
    }
}

/// The arguments that open its screen for a conversation. Its screen has no
/// place for instructions, conversation forking, or attached MCP servers.
pub(crate) fn screen(conversation: &Conversation) -> Result<Vec<String>, String> {
    if conversation.instructions.is_some() {
        return Err("Antigravity's screen takes no instructions".into());
    }
    if conversation.fork && conversation.resume.is_some() {
        return Err("Antigravity's screen cannot fork a conversation".into());
    }
    if !conversation.mcp_servers.is_empty() {
        return Err("Antigravity's screen takes no MCP servers".into());
    }
    let options = [
        ("--model", &conversation.model),
        ("--effort", &conversation.effort),
        ("--conversation", &conversation.resume),
    ];
    let given = options
        .into_iter()
        .filter_map(|(option, value)| Some((option, value.as_ref()?)));
    Ok(given
        .map(|(option, value)| format!("{option}={value}"))
        .collect())
}

/// Tools that start, message, or manage subagents in Antigravity.
const SUBAGENT_TOOLS: [&str; 6] = [
    "invoke_subagent",
    "manage_subagents",
    "send_message",
    "define_subagent",
    "run_workflow",
    "swarm",
];

/// The files that set Antigravity to ask before every action, which it
/// reads from its home folder alone. It never asks before a search of the
/// web, subagent tools, `schedule`, or `manage_task` `send_input`, so hooks
/// block them when restricted.
fn files(permissions: &Permissions) -> Vec<(PathBuf, Vec<u8>)> {
    let settings = json!({"toolPermission": "strict"});
    let deny_cmd = |reason: &str| {
        let denied = json!({"decision": "deny", "reason": reason});
        format!("echo '{denied}'")
    };
    let hook = |matcher: &str, command: String| json!({"PreToolUse": [{"matcher": matcher, "hooks": [{"type": "command", "command": command}]}]});
    let mut hooks = serde_json::Map::new();
    if !permissions.search() {
        hooks.insert(
            "no-web-search".to_owned(),
            hook("search_web", deny_cmd("Searching the web is not allowed.")),
        );
    }
    if !permissions.subagents() {
        hooks.insert(
            "no-subagents".to_owned(),
            hook(
                &SUBAGENT_TOOLS.join("|"),
                deny_cmd("Subagents are not allowed."),
            ),
        );
    }
    if matches!(permissions, Permissions::Restricted { .. }) {
        hooks.insert(
            "no-schedule".to_owned(),
            hook(
                "schedule",
                deny_cmd("Scheduling background tasks is not allowed."),
            ),
        );
        let deny_input = deny_cmd("Sending input to background tasks is not allowed.");
        let task_input_cmd = format!(
            "grep -q '\"[Aa]ction\"[[:space:]]*:[[:space:]]*\"send_input\"' && {deny_input} || echo '{{}}'"
        );
        hooks.insert(
            "no-task-input".to_owned(),
            hook("manage_task", task_input_cmd),
        );
    }
    let file = |path: &str, content: Value| (PathBuf::from(path), content.to_string().into_bytes());
    vec![
        file(".gemini/antigravity-cli/settings.json", settings),
        file(".gemini/config/hooks.json", Value::Object(hooks)),
    ]
}

/// The action that a tool call stands for, by the name and the input that
/// Antigravity gives it, or by the kind and places of the call for a tool
/// not known by name. `None` for a tool that acts on nothing outside the
/// conversation.
pub(crate) fn action(call: &Value) -> Option<Action> {
    action_with_servers(call, &[])
}

fn action_with_servers(call: &Value, servers: &[String]) -> Option<Action> {
    let raw = input(call);
    let given = |fields: &[&str]| {
        let mut given = fields.iter().map(|field| text(raw, field));
        given.find(|value| !value.is_empty()).map(str::to_owned)
    };
    let path = |fields: &[&str]| given(fields).map(PathBuf::from);
    let name = text(call, "name");
    let known = match name {
        "read_file" | "view_file" => path(&["Path", "AbsolutePath"]).map(Action::Read),
        "list_dir" | "grep_search" | "find_by_name" => {
            path(&["DirectoryPath", "SearchPath", "SearchDirectory"]).map(Action::Look)
        }
        "write_file"
        | "write_to_file"
        | "edit_file"
        | "replace_file_content"
        | "multi_replace_file_content" => {
            path(&["TargetFile", "Path"]).map(|path| Action::Write(vec![path]))
        }
        "run_command" => given(&["CommandLine"]).map(Action::Command),
        "read_url" | "read_url_content" => given(&["Url"]).map(Action::Fetch),
        "search_web" => Some(Action::Search(text(raw, "query").to_owned())),
        "call_mcp_tool" => match (
            given(&["ServerName", "server_name", "serverName", "server"]),
            given(&["ToolName", "tool_name", "toolName", "tool"]),
        ) {
            (Some(server), Some(tool)) => Some(Action::Mcp { server, tool }),
            _ => None,
        },
        "read_resource" | "list_resources" => {
            given(&["ServerName", "server_name", "serverName", "server"]).map(|server| {
                Action::Mcp {
                    server,
                    tool: name.to_owned(),
                }
            })
        }
        // Seeing what was granted, updating the checklist, and subagents,
        // whose own tools ask in their turn when subagents are allowed.
        "list_permissions" | "update_steps" => {
            return None;
        }
        _ if SUBAGENT_TOOLS.contains(&name) => return None,
        _ => mcp_by_name(tool(call), servers),
    };
    known.or_else(|| fallback_action(call))
}

/// Parses an MCP action from a prefixed tool name (`mcp__<server>__<tool>`,
/// `mcp:<server>:<tool>`, or `mcp_<server>_<tool>`), preferring configured
/// MCP server names sorted longest-first when splitting single underscores.
fn mcp_by_name(name: &str, servers: &[String]) -> Option<Action> {
    let pair = if let Some(rest) = name.strip_prefix("mcp__") {
        rest.split_once("__")
    } else if let Some(rest) = name.strip_prefix("mcp:") {
        rest.split_once(':')
    } else if let Some(rest) = name.strip_prefix("mcp_") {
        servers
            .iter()
            .find_map(|server| {
                let tool = rest.strip_prefix(server.as_str())?.strip_prefix('_')?;
                Some((server.as_str(), tool))
            })
            .or_else(|| rest.split_once('_'))
    } else {
        None
    };
    let (server, tool) = pair?;
    (!server.is_empty() && !tool.is_empty()).then(|| Action::Mcp {
        server: server.to_owned(),
        tool: tool.to_owned(),
    })
}

/// The action for a tool call not recognized by name, from its kind,
/// locations, and input.
fn fallback_action(call: &Value) -> Option<Action> {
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

/// The id of the request that starts the exchange.
const INITIALIZE: u64 = 0;
/// The id of the request that opens the session.
const OPEN: u64 = 1;
/// The id of the request that signs out.
const LOGOUT: u64 = 1;

/// The request that starts the exchange.
fn initialize() -> Value {
    let client = json!({"name": env!("CARGO_CRATE_NAME"), "version": env!("CARGO_PKG_VERSION")});
    let params = json!({"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": client});
    request(INITIALIZE, "initialize", params)
}

/// The request that opens the session of a conversation, new, resumed, or
/// forked. It names no folder: the session is in the one where the program runs.
fn open(conversation: &Conversation) -> Value {
    let mcp_servers: Vec<Value> = conversation
        .mcp_servers
        .iter()
        .map(|(name, server)| match server {
            McpServer::Stdio { command, args, env } => {
                let env: Vec<Value> = env
                    .iter()
                    .map(|(k, v)| json!({"name": k, "value": v}))
                    .collect();
                json!({
                    "name": name,
                    "command": command,
                    "args": args,
                    "env": env,
                })
            }
            McpServer::Http { url, headers } => {
                let headers: Vec<Value> = headers
                    .iter()
                    .map(|(k, v)| json!({"name": k, "value": v}))
                    .collect();
                json!({
                    "type": "http",
                    "name": name,
                    "url": url,
                    "headers": headers,
                })
            }
        })
        .collect();
    let mut params = json!({"mcpServers": mcp_servers});
    let append = match (&conversation.instructions, &conversation.output_schema) {
        (Some(instructions), Some(schema)) => Some(format!(
            "{instructions}\n\nReturn your final response as valid JSON conforming strictly to \
             this JSON Schema, with no surrounding markdown or commentary:\n{schema}"
        )),
        (Some(instructions), None) => Some(instructions.clone()),
        (None, Some(schema)) => Some(format!(
            "Return your final response as valid JSON conforming strictly to this JSON Schema, \
             with no surrounding markdown or commentary:\n{schema}"
        )),
        (None, None) => None,
    };
    if let Some(append) = append {
        params["_meta"] = json!({"antigravity": {"systemPrompt": {"append": append}}});
    }
    let method = match (&conversation.resume, conversation.fork) {
        (Some(id), true) => {
            params["sessionId"] = json!(id);
            "session/fork"
        }
        (Some(id), false) => {
            params["sessionId"] = json!(id);
            "session/resume"
        }
        (None, _) => "session/new",
    };
    request(OPEN, method, params)
}

fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

/// What a request of this side was for.
enum Sent {
    Initialize,
    Open,
    /// One initial setting of the session.
    Setting,
    /// A mid-chat config change (`model` or `thought_level`).
    Change,
    /// A message of the caller, whose answer comes when its turn ends.
    Prompt,
}

/// The chat of one `agy acp` session.
struct Sessions {
    /// The request that opens the session.
    open: Value,
    /// Configured MCP server names sorted longest-first for `mcp_<server>_<tool>`.
    mcp_servers: Vec<String>,
    /// Whether subagent tools are allowed.
    subagents: bool,
    /// The settings to give the session once it is open: the id of each
    /// option, and its value.
    settings: Vec<(&'static str, String)>,
    /// Whether this conversation resumes or forks an existing session.
    resuming: bool,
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
    waiting: Vec<Message>,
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
    /// The program's question or elicitation requests waiting for a reply.
    questions: HashMap<String, (Value, String)>,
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
    fn prompt(&mut self, session: &str, message: &Message) -> Value {
        self.running += 1;
        let prompt: Vec<Value> = message
            .content
            .iter()
            .map(|block| match block {
                Content::Text(text) => json!({"type": "text", "text": text}),
                Content::Image { data, media_type } => {
                    json!({"type": "image", "data": data, "mimeType": media_type})
                }
            })
            .collect();
        let params = json!({"sessionId": session, "prompt": prompt});
        self.ask(Sent::Prompt, "session/prompt", params)
    }

    /// Requests a config option change on the live session, or updates the
    /// initial settings list if the session has not opened yet.
    fn set_option(&mut self, option: &'static str, value: &str) -> Vec<Value> {
        if self.broken {
            return Vec::new();
        }
        if let Some(session) = self.session.clone() {
            self.unsettled += 1;
            let params = json!({"sessionId": session, "configId": option, "value": value});
            return vec![self.ask(Sent::Change, "session/set_config_option", params)];
        }
        if let Some((_, existing)) = self.settings.iter_mut().find(|(k, _)| *k == option) {
            *existing = value.to_owned();
        } else {
            self.settings.push((option, value.to_owned()));
        }
        Vec::new()
    }

    /// Sends what waited, if the session now takes messages.
    fn release(&mut self, replies: &mut Vec<Value>) {
        let Some(session) = self.session.clone().filter(|_| self.unsettled == 0) else {
            return;
        };
        for message in take(&mut self.waiting) {
            replies.push(self.prompt(&session, &message));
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
            (Some(Sent::Setting | Sent::Change), None) => {
                self.unsettled = self.unsettled.saturating_sub(1);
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
                    reason => classify_failure(reason.to_owned(), false, false, false),
                }));
            }
            (Some(sent), Some(error)) => {
                let is_open = matches!(sent, Sent::Open);
                match sent {
                    Sent::Prompt => self.ended(events),
                    Sent::Change => {
                        self.unsettled = self.unsettled.saturating_sub(1);
                        if self.running > 0 {
                            // A turn is still running and may hold pending
                            // permission or question requests: surface the
                            // rejected config change without ending the turn.
                            events.push(Event::Other(message.clone()));
                            self.release(replies);
                            return;
                        }
                        self.waiting.clear();
                        self.interrupt_waits = false;
                    }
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
                let auth_required = error["code"].as_i64() == Some(-32000)
                    && reason.to_ascii_lowercase().contains("auth");
                events.push(Event::Ended(classify_failure(
                    reason,
                    is_open && self.resuming,
                    false,
                    auth_required,
                )));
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
        self.questions.clear();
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
                if !piece.is_empty() {
                    events.push(Event::TextDelta(piece.to_owned()));
                    self.said.push_str(piece);
                }
            }
            "agent_thought_chunk" => {
                if !self.said.is_empty() {
                    self.flush(events);
                }
                if !piece.is_empty() {
                    events.push(Event::ThinkingDelta(piece.to_owned()));
                    self.thought.push_str(piece);
                }
            }
            "tool_call" | "tool_call_update" => {
                self.flush(events);
                let id = text(update, "toolCallId");
                if self.tools.insert(id.to_owned()) {
                    let name = tool(update);
                    let action = action_with_servers(update, &self.mcp_servers)
                        .unwrap_or_else(|| Action::Other(name.to_owned()));
                    let raw = input(update);
                    events.push(Event::ToolCall {
                        id: id.to_owned(),
                        action,
                        name: name.to_owned(),
                        input: raw.clone(),
                        diffs: diffs(update),
                    });
                    if name == "update_steps"
                        && let Some(plan) = plan_from_steps(raw)
                    {
                        events.push(Event::Plan(plan));
                    }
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
            "usage_update" => {
                self.flush(events);
                if let Some(size) = update["size"].as_u64().filter(|&s| s > 0) {
                    let used = update["used"].as_u64().unwrap_or(0);
                    events.push(Event::Context(Context { used, size }));
                }
            }
            "plan" => {
                self.flush(events);
                let steps = update["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|entry| Step {
                        description: text(entry, "content").to_owned(),
                        status: step_status(text(entry, "status")),
                    })
                    .collect();
                events.push(Event::Plan(Plan {
                    explanation: None,
                    steps,
                }));
            }
            _ => events.push(Event::Other(message.clone())),
        }
    }

    /// Reads a request of the program.
    fn hear_request(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let (id, method, params) = (&message["id"], text(message, "method"), &message["params"]);
        match method {
            "session/request_permission" => {
                self.flush(events);
                let call = &params["toolCall"];
                if SUBAGENT_TOOLS.contains(&text(call, "name")) {
                    replies.push(chosen(id, &params["options"], self.subagents));
                    return;
                }
                let Some(action) = action_with_servers(call, &self.mcp_servers) else {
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
            }
            "session/ask_question" | "session/request_user_input" | "elicitation/create" => {
                self.flush(events);
                self.questions
                    .insert(id.to_string(), (id.clone(), method.to_owned()));
                events.push(Event::Question {
                    id: id.to_string(),
                    questions: questions_from_params(params),
                });
            }
            _ => {
                // Without an answer, the program would wait for ever.
                let error = json!({"code": -32601, "message": "This request is not supported."});
                replies.push(json!({"jsonrpc": "2.0", "id": id, "error": error}));
                events.push(Event::Other(message.clone()));
            }
        }
    }
}

impl Chat for Sessions {
    fn opening(&mut self) -> Vec<Value> {
        vec![initialize(), self.open.clone()]
    }

    fn send(&mut self, message: &Message) -> Vec<Value> {
        if self.broken {
            return Vec::new();
        }
        self.waiting.push(message.clone());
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

    fn reply(
        &mut self,
        request: &str,
        answers: Option<&BTreeMap<String, Vec<String>>>,
    ) -> Vec<Value> {
        let Some((id, method)) = self.questions.remove(request) else {
            return Vec::new();
        };
        let result = if method == "elicitation/create" {
            match answers {
                Some(answers) => json!({"action": "accept", "content": answers}),
                None => json!({"action": "decline"}),
            }
        } else {
            match answers {
                Some(answers) => json!({"answers": answers}),
                None => json!({"cancelled": true}),
            }
        };
        vec![json!({"jsonrpc": "2.0", "id": id, "result": result})]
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

    fn set_model(&mut self, model: &str) -> Vec<Value> {
        self.set_option("model", model)
    }

    fn set_effort(&mut self, effort: &str) -> Vec<Value> {
        self.set_option("thought_level", effort)
    }

    fn read(
        &mut self,
        message: &Value,
        events: &mut Vec<Event>,
        replies: &mut Vec<Value>,
        _cancelled: &mut Vec<String>,
    ) {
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

/// The name of the tool that a tool call uses.
pub(crate) fn tool(call: &Value) -> &str {
    let names = ["name", "kind", "title"].map(|field| text(call, field));
    names
        .into_iter()
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

/// What a tool call is given.
pub(crate) fn input(call: &Value) -> &Value {
    match &call["rawInput"] {
        Value::Null => &call["args"],
        input => input,
    }
}

/// File edits carried by an Antigravity tool call, from ACP diff content or
/// Antigravity's raw tool input.
pub(crate) fn diffs(update: &Value) -> Vec<Diff> {
    let mut found: Vec<Diff> = update["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| text(part, "type") == "diff")
        .filter_map(|part| {
            let path = part["path"].as_str().filter(|p| !p.is_empty())?;
            Some(Diff {
                path: PathBuf::from(path),
                old: part["oldText"].as_str().map(str::to_owned),
                new: part["newText"].as_str().map(str::to_owned),
                patch: None,
            })
        })
        .collect();
    if !found.is_empty() {
        return found;
    }
    let raw = input(update);
    let path = ["TargetFile", "Path"]
        .into_iter()
        .map(|field| text(raw, field))
        .find(|p| !p.is_empty());
    let Some(path) = path else {
        return found;
    };
    match text(update, "name") {
        "replace_file_content" => found.push(Diff {
            path: PathBuf::from(path),
            old: raw["TargetContent"].as_str().map(str::to_owned),
            new: raw["ReplacementContent"].as_str().map(str::to_owned),
            patch: None,
        }),
        "multi_replace_file_content" => {
            for chunk in raw["ReplacementChunks"].as_array().into_iter().flatten() {
                found.push(Diff {
                    path: PathBuf::from(path),
                    old: chunk["TargetContent"].as_str().map(str::to_owned),
                    new: chunk["ReplacementContent"].as_str().map(str::to_owned),
                    patch: None,
                });
            }
        }
        "edit_file" => {
            if let Some(edits) = raw["Edits"].as_array() {
                for edit in edits {
                    found.push(Diff {
                        path: PathBuf::from(path),
                        old: edit["Target"].as_str().map(str::to_owned),
                        new: edit["Replacement"].as_str().map(str::to_owned),
                        patch: None,
                    });
                }
            } else {
                found.push(Diff {
                    path: PathBuf::from(path),
                    old: raw["Target"].as_str().map(str::to_owned),
                    new: raw["Replacement"].as_str().map(str::to_owned),
                    patch: None,
                });
            }
        }
        "write_file" | "write_to_file" => {
            let new = raw["CodeContent"]
                .as_str()
                .or_else(|| raw["Content"].as_str())
                .map(str::to_owned);
            found.push(Diff {
                path: PathBuf::from(path),
                old: None,
                new,
                patch: None,
            });
        }
        _ => {}
    }
    found
}

/// Questions parsed from Antigravity's question or elicitation RPC params.
fn questions_from_params(params: &Value) -> Vec<Question> {
    if let Some(list) = params["questions"].as_array() {
        return list
            .iter()
            .enumerate()
            .map(|(idx, q)| {
                let prompt = ["question", "prompt", "message"]
                    .into_iter()
                    .map(|f| text(q, f))
                    .find(|s| !s.is_empty())
                    .unwrap_or_default()
                    .to_owned();
                let id = match text(q, "id") {
                    "" if !prompt.is_empty() => prompt.clone(),
                    "" => idx.to_string(),
                    id => id.to_owned(),
                };
                let header = q["header"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let options = q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|opt| match opt.as_str() {
                        Some(label) => QuestionOption {
                            label: label.to_owned(),
                            description: None,
                        },
                        None => QuestionOption {
                            label: text(opt, "label").to_owned(),
                            description: opt["description"]
                                .as_str()
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned),
                        },
                    })
                    .collect();
                let multi_select = q["is_multi_select"]
                    .as_bool()
                    .or_else(|| q["multiSelect"].as_bool())
                    .unwrap_or(false);
                let secret = q["isSecret"]
                    .as_bool()
                    .or_else(|| q["secret"].as_bool())
                    .unwrap_or(false);
                Question {
                    id,
                    header,
                    prompt,
                    options,
                    multi_select,
                    secret,
                }
            })
            .collect();
    }
    let message = text(params, "message");
    if message.is_empty() {
        return Vec::new();
    }
    vec![Question {
        id: "response".to_owned(),
        header: None,
        prompt: message.to_owned(),
        options: Vec::new(),
        multi_select: false,
        secret: false,
    }]
}

/// A plan built from Antigravity's `update_steps` tool input.
pub(crate) fn plan_from_steps(raw: &Value) -> Option<Plan> {
    let steps = raw["steps"].as_array()?;
    let steps = steps
        .iter()
        .map(|step| Step {
            description: text(step, "title").to_owned(),
            status: step_status(text(step, "status")),
        })
        .collect();
    Some(Plan {
        explanation: None,
        steps,
    })
}

/// What the use of a tool gave: the text it shows, or the output it kept.
pub(crate) fn output(update: &Value) -> String {
    let shown = update["content"].as_array().into_iter().flatten();
    let texts: Vec<&str> = shown
        .map(|part| text(&part["content"], "text"))
        .filter(|text| !text.is_empty())
        .collect();
    if texts.is_empty() {
        text(&update["rawOutput"], "output").to_owned()
    } else {
        texts.join("\n")
    }
}

/// The tokens that a turn used. Antigravity counts reasoning apart from the
/// rest of what the agent wrote.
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

/// How Antigravity does an errand on the account of its home folder. A
/// sign-in shows a code on the page, which goes back to its program, and a
/// sign-out uses `agy acp`'s `logout` request.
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
        // Dedicated quota command: returns JSON when limits exist, fails at
        // once when signed out (unlike `--print /usage`, which waits 60s for
        // OAuth).
        Operation::Read => way(&["usage", "--json"], Vec::new(), read_account),
        Operation::SignOut => {
            let logout = request(LOGOUT, "logout", json!({}));
            way(&["acp"], vec![initialize(), logout], signed_out)
        }
    }
}

/// The outcome of a sign-out, by the answer to the request.
fn signed_out(heard: &Heard, _: bool) -> Result<Outcome, String> {
    heard.answer(LOGOUT).map(|_| Outcome::SignedOut)
}

/// The account, from `agy usage --json` (or legacy tab-separated lines).
/// Distinguishes signed-out errors ("please sign in" / "authentication
/// required"), signed-in accounts without a published quota summary
/// ("no quota summary is available"), and actual quota limits.
fn read_account(heard: &Heard, _: bool) -> Result<Outcome, String> {
    if let Some(limits) = json_limits(&heard.lines) {
        return Ok(Outcome::Limits(limits));
    }
    let limits: Vec<Limit> = heard.lines.iter().filter_map(|line| limit(line)).collect();
    if !limits.is_empty() {
        return Ok(Outcome::Limits(limits));
    }
    let signed_out = |line: &String| {
        let lower = line.to_lowercase();
        lower.contains("authentication required") || lower.contains("please sign in")
    };
    if heard.lines.iter().any(signed_out) {
        return Ok(Outcome::SignedOut);
    }
    let no_quota = |line: &String| {
        line.to_lowercase()
            .contains("no quota summary is available")
    };
    if heard.lines.iter().any(no_quota) {
        return Ok(Outcome::Limits(Vec::new()));
    }
    Err(heard.reason())
}

/// Parses structured JSON quota output (such as `agy usage --json`), if
/// present in the program's output.
fn json_limits(lines: &[String]) -> Option<Vec<Limit>> {
    let joined = lines.join("\n");
    let parsed: Value = serde_json::from_str(joined.trim()).ok()?;
    let entries = parsed
        .as_array()
        .or_else(|| parsed["limits"].as_array())
        .or_else(|| parsed["quotas"].as_array())?;
    let limits: Vec<Limit> = entries
        .iter()
        .filter_map(|entry| {
            let used = entry["used"]
                .as_f64()
                .or_else(|| entry["remainingFraction"].as_f64().map(|r| 1.0 - r))
                .or_else(|| {
                    entry["remainingPercent"]
                        .as_f64()
                        .map(|p| (100.0 - p) / 100.0)
                })?;
            let covers = ["covers", "model", "label", "group"]
                .into_iter()
                .find_map(|f| {
                    entry[f]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                });
            let window_minutes = entry["windowMinutes"]
                .as_u64()
                .or_else(|| entry["window_minutes"].as_u64());
            let resets_at = entry["resetsAt"]
                .as_u64()
                .or_else(|| entry["resets_at"].as_u64())
                .or_else(|| {
                    entry["resetsAt"]
                        .as_str()
                        .or_else(|| entry["resetTime"].as_str())
                        .and_then(account::seconds)
                        .filter(|&s| s > 0)
                });
            Some(Limit {
                covers,
                window_minutes,
                used: used.clamp(0.0, 1.0),
                resets_at,
            })
        })
        .collect();
    (!limits.is_empty()).then_some(limits)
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
