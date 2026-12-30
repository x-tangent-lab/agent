//! Codex: its app server, `codex app-server`, the JSON-RPC messages of a
//! chat there, one per line, and the actions its requests stand for.

use std::collections::{BTreeMap, HashMap};
use std::mem::take;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::account::{self, Heard, Way};
use crate::json::text;
use crate::rules::plain;
use crate::{
    Action, Chat, Content, Context, Conversation, Diff, End, Event, Limit, McpServer, Message,
    Needs, Operation, Outcome, Plan, Question, QuestionOption, Setup, Step, Usage,
    classify_failure, step_status,
};

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    // The program renews its login at the second one.
    destinations: &[("chatgpt.com", 443), ("auth.openai.com", 443)],
    api_destinations: &[("api.openai.com", 443)],
    api_key_env: &["OPENAI_API_KEY"],
    login: ".codex/auth.json",
    conversations: ".codex/sessions",
    settings: &[".codex/config.toml", ".codex/rules"],
    state_paths: &[
        ".codex/sessions",
        ".codex/session_index.jsonl",
        ".codex/history.jsonl",
        ".codex/models_cache.json",
        ".codex/shell_snapshots",
        ".codex/cache",
        ".codex/plugins",
        ".codex/skills",
        ".codex/state_5.sqlite",
        ".codex/thread_history_1.sqlite",
        ".codex/logs_2.sqlite",
        ".codex/memories_1.sqlite",
        ".codex/queue_1.sqlite",
        ".codex/goals_1.sqlite",
        ".codex/app-server-control",
        ".codex/app-server-daemon",
        ".codex/ipc",
        ".codex/mcp-oauth-locks",
        ".codex/thread-writer-locks",
        ".codex/version.json",
    ],
    // Codex has no variable for this.
    no_update: &[],
    elsewhere: &["CODEX_HOME"],
};

/// The arguments of a run, and how to speak with its program. What the
/// conversation is opened with goes in the opening messages, so the
/// arguments hold none of it.
pub(crate) fn session(conversation: &Conversation) -> Setup {
    let chat = Threaded {
        open: open(conversation),
        resumed: conversation.resume.is_some(),
        output_schema: conversation.output_schema.clone(),
        model_override: None,
        effort_override: None,
        thread: None,
        turn: None,
        broken: false,
        waiting: Vec::new(),
        coming: 0,
        interrupt_waits: false,
        sent: HashMap::new(),
        next: OPEN + 1,
        asked: HashMap::new(),
        questions: HashMap::new(),
        items: Items::default(),
    };
    Setup {
        arguments: vec!["app-server".to_owned()],
        files: Vec::new(),
        chat: Box::new(chat),
    }
}

/// The arguments that open its screen for a conversation: what a thread
/// takes in its request, as settings.
pub(crate) fn screen(conversation: &Conversation) -> Result<Vec<String>, String> {
    if let Some(id) = &conversation.resume {
        crate::validate_session_id(id).map_err(|error| error.to_string())?;
    }
    let mut arguments = Vec::new();
    if conversation.resume.is_some() {
        arguments.push(if conversation.fork { "fork" } else { "resume" }.to_owned());
    }
    if let Some(model) = &conversation.model {
        arguments.push(format!("--model={model}"));
    }
    let settings = [
        ("model_reasoning_effort", &conversation.effort),
        ("developer_instructions", &conversation.instructions),
    ];
    for (key, value) in settings {
        if let Some(value) = value {
            // A text in JSON is one in TOML too.
            arguments.push(format!("--config={key}={}", json!(value)));
        }
    }
    if !conversation.mcp_servers.is_empty() {
        arguments.push(format!(
            "--config=mcp_servers={}",
            toml_mcp_servers(&conversation.mcp_servers)
        ));
    }
    arguments.extend(conversation.resume.clone());
    Ok(arguments)
}

fn toml_string(value: &str) -> String {
    json!(value).to_string()
}

fn toml_map(map: &BTreeMap<String, String>) -> String {
    let entries: Vec<String> = map
        .iter()
        .map(|(k, v)| format!("{}={}", toml_string(k), toml_string(v)))
        .collect();
    format!("{{{}}}", entries.join(","))
}

fn toml_mcp_servers(servers: &BTreeMap<String, McpServer>) -> String {
    let entries: Vec<String> = servers
        .iter()
        .map(|(name, server)| {
            let mut fields = Vec::new();
            match server {
                McpServer::Stdio { command, args, env } => {
                    fields.push(format!("command={}", toml_string(command)));
                    if !args.is_empty() {
                        let items: Vec<String> = args.iter().map(|a| toml_string(a)).collect();
                        fields.push(format!("args=[{}]", items.join(",")));
                    }
                    if !env.is_empty() {
                        fields.push(format!("env={}", toml_map(env)));
                    }
                }
                McpServer::Http { url, headers } => {
                    fields.push(format!("url={}", toml_string(url)));
                    if !headers.is_empty() {
                        fields.push(format!("http_headers={}", toml_map(headers)));
                    }
                }
            }
            format!("{}={{{}}}", toml_string(name), fields.join(","))
        })
        .collect();
    format!("{{{}}}", entries.join(","))
}

/// The id of the request that starts the exchange.
const INITIALIZE: u64 = 0;
/// The id of the request that opens the thread.
const OPEN: u64 = 1;
/// The id of the request that reads the account.
const ACCOUNT: u64 = 1;
/// The id of the request that reads the limits of the plan.
const LIMITS: u64 = 2;

/// The messages that start the exchange.
fn initialize() -> [Value; 2] {
    let client = json!({
        "name": env!("CARGO_CRATE_NAME"),
        "title": null,
        "version": env!("CARGO_PKG_VERSION"),
    });
    let initialize = json!({"clientInfo": client, "capabilities": null});
    [
        json!({"id": INITIALIZE, "method": "initialize", "params": initialize}),
        json!({"method": "initialized"}),
    ]
}

/// How Codex does an errand on the account of its home folder. A sign-in
/// shows a code to type on the page, and so needs no port of this machine
/// that a browser comes back to. A sign-in or a sign-out also cancels the
/// login that the home held, on the servers of OpenAI.
pub(crate) fn errand(operation: Operation) -> Way {
    let way = |arguments: &[&str], outcome| Way {
        arguments: arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect(),
        opening: Vec::new(),
        typed: false,
        outcome,
    };
    match operation {
        Operation::SignIn => Way {
            typed: true,
            ..way(&["login", "--device-auth"], account::signed_in)
        },
        Operation::Read => {
            let read = |id, method| json!({"id": id, "method": method, "params": {}});
            let mut opening = initialize().to_vec();
            opening.push(read(ACCOUNT, "account/read"));
            opening.push(read(LIMITS, "account/rateLimits/read"));
            Way {
                opening,
                ..way(&["app-server"], read_account)
            }
        }
        Operation::SignOut => way(&["logout"], account::signed_out),
    }
}

/// The account that the app server read, and the limits of its plan.
fn read_account(heard: &Heard, _: bool) -> Result<Outcome, String> {
    let account = &heard.answer(ACCOUNT)?["account"];
    if account.is_null() {
        return Ok(Outcome::SignedOut);
    }
    if text(account, "type") == "apiKey" {
        return Ok(Outcome::ApiKey {
            source: Some("OPENAI_API_KEY".to_owned()),
            warning: account::API_KEY_WARNING.to_owned(),
        });
    }
    let reported = heard.answer(LIMITS)?;
    let each = reported["rateLimitsByLimitId"].as_object();
    let snapshots = each.map_or_else(
        || vec![&reported["rateLimits"]],
        |each| each.values().collect(),
    );
    Ok(Outcome::Limits(
        snapshots.into_iter().flat_map(limits).collect(),
    ))
}

/// The request that opens the thread of a conversation, new or resumed.
fn open(conversation: &Conversation) -> Value {
    // Codex asks before every command, reads included, and before every
    // change of a file, unless one of its own rules allows it: with no such
    // rule, nothing. Its sandbox is off, so that what is allowed does all
    // it does.
    let mut params = json!({"approvalPolicy": "untrusted", "sandbox": "danger-full-access"});
    let mut config = serde_json::Map::new();
    // It never asks before a search of the web or a subagent: each is on or off.
    if !conversation.permissions.search() {
        config.insert("web_search".to_owned(), json!("disabled"));
    }
    if !conversation.permissions.subagents() {
        config.insert(
            "features".to_owned(),
            json!({"multi_agent": false, "multi_agent_v2": false}),
        );
    }
    if let Some(effort) = &conversation.effort {
        config.insert("model_reasoning_effort".to_owned(), json!(effort));
    }
    if !conversation.mcp_servers.is_empty() {
        let mut servers = serde_json::Map::new();
        for (name, server) in &conversation.mcp_servers {
            let entry = match server {
                McpServer::Stdio { command, args, env } => {
                    let mut map = serde_json::Map::new();
                    map.insert("command".to_owned(), json!(command));
                    if !args.is_empty() {
                        map.insert("args".to_owned(), json!(args));
                    }
                    if !env.is_empty() {
                        map.insert("env".to_owned(), json!(env));
                    }
                    map.insert("default_tools_approval_mode".to_owned(), json!("prompt"));
                    Value::Object(map)
                }
                McpServer::Http { url, headers } => {
                    let mut map = serde_json::Map::new();
                    map.insert("url".to_owned(), json!(url));
                    if !headers.is_empty() {
                        map.insert("http_headers".to_owned(), json!(headers));
                    }
                    map.insert("default_tools_approval_mode".to_owned(), json!("prompt"));
                    Value::Object(map)
                }
            };
            servers.insert(name.clone(), entry);
        }
        config.insert("mcp_servers".to_owned(), Value::Object(servers));
    }
    if !config.is_empty() {
        params["config"] = Value::Object(config);
    }
    if let Some(instructions) = &conversation.instructions {
        params["developerInstructions"] = json!(instructions);
    }
    if let Some(model) = &conversation.model {
        params["model"] = json!(model);
    }
    let method = match (&conversation.resume, conversation.fork) {
        (Some(id), true) => {
            params["threadId"] = json!(id);
            params["excludeTurns"] = json!(true);
            "thread/fork"
        }
        (Some(id), false) => {
            // The turns of before are the caller's to keep, not Codex's to
            // send again.
            params["threadId"] = json!(id);
            params["excludeTurns"] = json!(true);
            "thread/resume"
        }
        (None, _) => "thread/start",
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
    /// Whether this conversation resumes or forks an existing thread.
    resumed: bool,
    /// Optional JSON Schema constraining each turn's final response.
    output_schema: Option<Value>,
    /// Model override applied on subsequent `turn/start` requests.
    model_override: Option<String>,
    /// Effort override applied on subsequent `turn/start` requests.
    effort_override: Option<String>,
    /// The thread, once it is open.
    thread: Option<String>,
    /// The turn that runs.
    turn: Option<String>,
    /// Whether opening the thread failed: no message can ever run.
    broken: bool,
    /// The messages that wait for the thread to open.
    waiting: Vec<Message>,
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
    /// The server's `item/tool/requestUserInput` requests waiting for a reply.
    questions: HashMap<String, Value>,
    items: Items,
}

impl Threaded {
    /// The request for a turn with this message.
    fn turn_start(&mut self, thread: &str, message: &Message) -> Value {
        let id = self.request(Some(Sent::Turn));
        let input: Vec<Value> = message
            .content
            .iter()
            .map(|block| match block {
                Content::Text(text) => json!({"type": "text", "text": text, "text_elements": []}),
                Content::Image { data, media_type } => {
                    json!({"type": "image", "url": format!("data:{media_type};base64,{data}")})
                }
            })
            .collect();
        let mut params = json!({"threadId": thread, "input": input});
        if let Some(model) = &self.model_override {
            params["model"] = json!(model);
        }
        if let Some(effort) = &self.effort_override {
            params["effort"] = json!(effort);
        }
        if let Some(schema) = &self.output_schema {
            params["outputSchema"] = schema.clone();
        }
        json!({"id": id, "method": "turn/start", "params": params})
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
                for message in take(&mut self.waiting) {
                    replies.push(self.turn_start(thread, &message));
                }
            }
            // The request was taken, and there is nothing more to it.
            (Some(Sent::Initialize | Sent::Turn), _) | (None, _) if !failed => {}
            // No turn comes from a request that failed, nor from a thread
            // that did not open.
            (Some(sent), _) => {
                let is_open = matches!(sent, Sent::Open);
                match sent {
                    Sent::Turn => self.coming = self.coming.saturating_sub(1),
                    Sent::Initialize | Sent::Open => {
                        self.broken = true;
                        self.coming = 0;
                        self.waiting.clear();
                    }
                }
                self.interrupt_waits &= self.coming > 0;
                let end = if failed {
                    let reason = text(&message["error"], "message").to_owned();
                    classify_failure(reason, is_open && self.resumed, false, false)
                } else {
                    End::Failed("The program opened no thread.".to_owned())
                };
                events.push(Event::Ended(end));
            }
            (None, _) => events.push(Event::Other(message.clone())),
        }
    }

    /// Reads something the server tells.
    fn hear_news(
        &mut self,
        message: &Value,
        events: &mut Vec<Event>,
        replies: &mut Vec<Value>,
        cancelled: &mut Vec<String>,
    ) {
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
                self.asked.clear();
                self.questions.clear();
                let turn = &params["turn"];
                events.push(Event::Ended(match text(turn, "status") {
                    "completed" => End::Done,
                    "interrupted" => End::Interrupted,
                    _ => {
                        let error = &turn["error"];
                        let reason = text(error, "message").to_owned();
                        let info = &error["codexErrorInfo"];
                        let auth_required = info.as_str() == Some("unauthorized")
                            || info.as_object().is_some_and(|obj| {
                                obj.values()
                                    .any(|v| v["httpStatusCode"].as_u64() == Some(401))
                            });
                        classify_failure(reason, false, false, auth_required)
                    }
                }));
                true
            }
            "item/started" | "item/completed" => {
                let complete = method == "item/completed";
                self.items.hear(&params["item"], complete, events)
            }
            "item/agentMessage/delta" => {
                let delta = text(params, "delta");
                if !delta.is_empty() {
                    events.push(Event::TextDelta(delta.to_owned()));
                }
                true
            }
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                let delta = text(params, "delta");
                if !delta.is_empty() {
                    events.push(Event::ThinkingDelta(delta.to_owned()));
                }
                true
            }
            "item/reasoning/summaryPartAdded" => true,
            "thread/tokenUsage/updated" => {
                let info = &params["tokenUsage"];
                events.push(usage(&info["total"]));
                if let Some(size) = info["modelContextWindow"].as_u64().filter(|&s| s > 0) {
                    let used = info["last"]["inputTokens"].as_u64().unwrap_or(0);
                    events.push(Event::Context(Context { used, size }));
                }
                true
            }
            "turn/plan/updated" => {
                let explanation = params["explanation"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let steps = params["plan"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|step| Step {
                        description: text(step, "step").to_owned(),
                        status: step_status(text(step, "status")),
                    })
                    .collect();
                events.push(Event::Plan(Plan { explanation, steps }));
                true
            }
            // The server no longer waits for this answer.
            "serverRequest/resolved" => {
                let id = params["requestId"].to_string();
                self.asked.remove(&id);
                self.questions.remove(&id);
                cancelled.push(id);
                true
            }
            _ => false,
        };
        if !understood {
            events.push(Event::Other(message.clone()));
        }
    }

    /// Reads a request of the server: one for a permission or user input,
    /// or one that is refused at once.
    fn hear_request(&mut self, message: &Value, events: &mut Vec<Event>, replies: &mut Vec<Value>) {
        let (id, method, params) = (&message["id"], text(message, "method"), &message["params"]);
        if method == "item/tool/requestUserInput" {
            self.questions.insert(id.to_string(), id.clone());
            events.push(Event::Question {
                id: id.to_string(),
                questions: questions_from_params(params),
            });
            return;
        }
        let action = match method {
            "item/commandExecution/requestApproval" => match text(params, "kind") {
                // Input for a program that a command started, which does
                // with it what it does.
                "writeStdin" => Some(Action::Other("writeStdin".to_owned())),
                _ => Some(Action::Command(script(text(params, "command")))),
            },
            "item/fileChange/requestApproval" => {
                Some(Action::Write(self.items.changed(text(params, "itemId"))))
            }
            "item/permissions/requestApproval" => Some(Action::Other("permissions".to_owned())),
            // Codex asks before a tool of an MCP server as the server would
            // ask its user.
            "mcpServer/elicitation/request"
                if text(&params["_meta"], "codex_approval_kind") == "mcp_tool_call" =>
            {
                let server = text(params, "serverName");
                Some(Action::Mcp {
                    server: server.to_owned(),
                    tool: self.items.tool_of(server),
                })
            }
            _ => None,
        };
        match action {
            Some(action) => {
                let request = (id.clone(), method.to_owned(), params.clone());
                self.asked.insert(id.to_string(), request);
                let tool = method
                    .strip_prefix("item/")
                    .and_then(|method| method.strip_suffix("/requestApproval"))
                    .unwrap_or("mcpToolCall");
                events.push(Event::Permission {
                    id: id.to_string(),
                    action,
                    tool: tool.to_owned(),
                    input: params.clone(),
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

/// The command line that the agent wrote, which Codex gives to a shell as
/// `<shell> -lc '<line>'`.
fn script(command: &str) -> String {
    let shell =
        |program: &str| ["bash", "sh", "zsh"].contains(&program.rsplit('/').next().unwrap_or(""));
    match plain(command).as_deref() {
        Some([program, flag, line]) if shell(program) && ["-c", "-lc"].contains(&flag.as_str()) => {
            line.clone()
        }
        _ => command.to_owned(),
    }
}

impl Chat for Threaded {
    fn opening(&mut self) -> Vec<Value> {
        self.sent.insert(INITIALIZE, Sent::Initialize);
        self.sent.insert(OPEN, Sent::Open);
        let mut opening = initialize().to_vec();
        opening.push(self.open.clone());
        opening
    }

    fn send(&mut self, message: &Message) -> Vec<Value> {
        if self.broken {
            return Vec::new();
        }
        self.coming += 1;
        match self.thread.clone() {
            Some(thread) => vec![self.turn_start(&thread, message)],
            None => {
                self.waiting.push(message.clone());
                Vec::new()
            }
        }
    }

    fn answer(&mut self, request: &str, allow: bool) -> Vec<Value> {
        let Some((id, method, params)) = self.asked.remove(request) else {
            return Vec::new();
        };
        let result = match method.as_str() {
            // The agent asks for permissions that last, and gets them for
            // the turn, or none.
            "item/permissions/requestApproval" => {
                let granted = if allow {
                    params["permissions"].clone()
                } else {
                    json!({})
                };
                json!({"permissions": granted, "scope": "turn"})
            }
            "mcpServer/elicitation/request" if allow => json!({"action": "accept", "content": {}}),
            "mcpServer/elicitation/request" => json!({"action": "decline", "content": null}),
            _ if allow => json!({"decision": "accept"}),
            _ => json!({"decision": "decline"}),
        };
        vec![json!({"id": id, "result": result})]
    }

    fn reply(
        &mut self,
        request: &str,
        answers: Option<&BTreeMap<String, Vec<String>>>,
    ) -> Vec<Value> {
        let Some(id) = self.questions.remove(request) else {
            return Vec::new();
        };
        let mapped: serde_json::Map<String, Value> = answers
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), json!({"answers": v})))
            .collect();
        vec![json!({"id": id, "result": {"answers": mapped}})]
    }

    fn busy(&self) -> bool {
        self.coming > 0 || self.turn.is_some()
    }

    // Codex counts the whole thread, and tells that count again when the
    // thread is resumed.
    fn counts_turns(&self) -> bool {
        false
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

    fn set_model(&mut self, model: &str) -> Vec<Value> {
        self.model_override = Some(model.to_owned());
        Vec::new()
    }

    fn set_effort(&mut self, effort: &str) -> Vec<Value> {
        self.effort_override = Some(effort.to_owned());
        Vec::new()
    }

    fn read(
        &mut self,
        message: &Value,
        events: &mut Vec<Event>,
        replies: &mut Vec<Value>,
        cancelled: &mut Vec<String>,
    ) {
        match (message.get("method"), message.get("id")) {
            (Some(_), Some(_)) => self.hear_request(message, events, replies),
            (Some(_), None) => self.hear_news(message, events, replies, cancelled),
            (None, Some(_)) => self.hear_answer(message, events, replies),
            (None, None) => events.push(Event::Other(message.clone())),
        }
    }
}

/// The kinds of item that are the use of a tool.
const TOOLS: [&str; 4] = ["commandExecution", "fileChange", "mcpToolCall", "webSearch"];

/// The items of a conversation: what the agent says and does in a turn.
#[derive(Default)]
struct Items {
    /// The tool uses that started and have not ended, by id.
    started: HashMap<String, Value>,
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
                    self.started.remove(id).is_some()
                } else {
                    self.started.insert(id.to_owned(), item.clone()).is_some()
                };
                if !told {
                    events.push(Event::ToolCall {
                        id: id.to_owned(),
                        action: item_action(kind, item),
                        name: kind.to_owned(),
                        input: item.clone(),
                        diffs: item_diffs(kind, item),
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

impl Items {
    /// The files that a change which has started touches: each file it
    /// changes, and where it moves one.
    fn changed(&self, item: &str) -> Vec<PathBuf> {
        self.started
            .get(item)
            .map(changed_paths)
            .unwrap_or_default()
    }

    /// The tool of this MCP server whose use has started, or empty when none
    /// or multiple distinct tools on the same server are in flight so the
    /// permission engine fails closed.
    fn tool_of(&self, server: &str) -> String {
        let mut found: Option<&str> = None;
        for item in self.started.values() {
            if text(item, "type") != "mcpToolCall" || text(item, "server") != server {
                continue;
            }
            let tool = text(item, "tool");
            if tool.is_empty() {
                return String::new();
            }
            match found {
                None => found = Some(tool),
                Some(prev) if prev == tool => {}
                Some(_) => return String::new(),
            }
        }
        found.unwrap_or_default().to_owned()
    }
}

/// Questions parsed from Codex's `item/tool/requestUserInput` params.
fn questions_from_params(params: &Value) -> Vec<Question> {
    params["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| Question {
            id: text(q, "id").to_owned(),
            header: q["header"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            prompt: text(q, "question").to_owned(),
            options: q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|opt| QuestionOption {
                    label: text(opt, "label").to_owned(),
                    description: opt["description"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                })
                .collect(),
            multi_select: false,
            secret: q["isSecret"].as_bool().unwrap_or(false),
        })
        .collect()
}

/// The files that a `fileChange` item touches.
fn changed_paths(item: &Value) -> Vec<PathBuf> {
    let changes = item["changes"].as_array();
    let paths = changes.into_iter().flatten().flat_map(|change| {
        let path = change["path"].as_str().filter(|path| !path.is_empty());
        let moved = change["kind"]["move_path"]
            .as_str()
            .filter(|path| !path.is_empty());
        [path, moved].into_iter().flatten()
    });
    paths.map(PathBuf::from).collect()
}

/// The unified action for a Codex tool item.
pub(crate) fn item_action(kind: &str, item: &Value) -> Action {
    match kind {
        "commandExecution" => Action::Command(script(text(item, "command"))),
        "fileChange" => Action::Write(changed_paths(item)),
        "mcpToolCall" => Action::Mcp {
            server: text(item, "server").to_owned(),
            tool: text(item, "tool").to_owned(),
        },
        "webSearch" => Action::Search(text(item, "query").to_owned()),
        _ => Action::Other(kind.to_owned()),
    }
}

/// File edits carried by a Codex `fileChange` item.
pub(crate) fn item_diffs(kind: &str, item: &Value) -> Vec<Diff> {
    if kind != "fileChange" {
        return Vec::new();
    }
    item["changes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|change| {
            let path = change["path"].as_str().filter(|p| !p.is_empty())?;
            let patch = change["diff"]
                .as_str()
                .filter(|d| !d.is_empty())
                .map(str::to_owned);
            Some(Diff {
                path: PathBuf::from(path),
                old: None,
                new: None,
                patch,
            })
        })
        .collect()
}

/// The reasoning an item shows: a text, or the parts of a summary.
pub(crate) fn reasoning(item: &Value) -> String {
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
pub(crate) fn output(item: &Value) -> String {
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
pub(crate) fn failed(item: &Value) -> bool {
    let code = item["exitCode"].as_i64();
    text(item, "status") != "completed" || code.is_some_and(|code| code != 0)
}

/// The tokens that the conversation used so far.
fn usage(counts: &Value) -> Event {
    let count = |field: &str| counts[field].as_u64().unwrap_or(0);
    Event::Usage(Usage {
        input: count("inputTokens"),
        cached: count("cachedInputTokens"),
        stored: count("cacheWriteInputTokens"),
        output: count("outputTokens"),
    })
}

/// The limits of one snapshot that the server reports: those of the plan,
/// or those of the models that a name covers.
fn limits(snapshot: &Value) -> Vec<Limit> {
    let limit = |window: &Value| {
        Some(Limit {
            covers: snapshot["limitName"].as_str().map(str::to_owned),
            window_minutes: window["windowDurationMins"].as_u64(),
            used: window["usedPercent"].as_f64()? / 100.0,
            resets_at: window["resetsAt"].as_u64(),
        })
    };
    let windows = [&snapshot["primary"], &snapshot["secondary"]];
    windows.into_iter().filter_map(limit).collect()
}
