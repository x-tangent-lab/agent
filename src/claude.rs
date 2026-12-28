//! Claude Code: the arguments of its print mode, the JSON lines it reads
//! and writes there, and the actions its tools stand for.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::account::{self, Heard, Way};
use crate::json::text;
use crate::{
    Action, Chat, Content, Context, Conversation, Diff, End, Event, Limit, McpServer, Message,
    Needs, Operation, Outcome, Plan, Question, QuestionOption, Setup, Step, Stream, Usage,
    classify_failure, step_status,
};

/// Maximum byte length of `conversation.instructions` passed inline via
/// `--append-system-prompt`. Larger prompts spill to a temporary file passed
/// via `--append-system-prompt-file` in `Run` to stay well below Linux's
/// 128 KiB `MAX_ARG_STRLEN` limit.
#[cfg(feature = "run")]
pub(crate) const INLINE_INSTRUCTIONS_LIMIT: usize = 64 * 1024;

/// What its program needs around it.
pub(crate) const NEEDS: Needs = Needs {
    // The program renews its login at the second one.
    destinations: &[("api.anthropic.com", 443), ("platform.claude.com", 443)],
    api_destinations: &[("api.anthropic.com", 443)],
    api_key_env: &["ANTHROPIC_API_KEY"],
    login: ".claude/.credentials.json",
    conversations: ".claude/projects",
    settings: &[".claude/settings.json", ".claude.json"],
    state_paths: &[
        ".claude/projects",
        ".claude/sessions",
        ".claude/session-env",
        ".claude/file-history",
        ".claude/history.jsonl",
        ".claude/backups",
        ".claude/cache",
        ".claude/downloads",
        ".claude/feedback",
        ".claude/ide",
        ".claude/plugins",
        ".claude/shell-snapshots",
        ".claude/skills",
        ".claude/state",
        ".claude/stats-cache.json",
        ".claude/telemetry",
    ],
    no_update: &[("DISABLE_AUTOUPDATER", "1")],
    elsewhere: &["CLAUDE_CONFIG_DIR"],
};

/// The arguments of a run, and how to speak with its program.
pub(crate) fn session(conversation: &Conversation) -> Setup {
    Setup {
        arguments: arguments(conversation),
        files: Vec::new(),
        chat: Box::new(Streaming {
            subagents: conversation.permissions.subagents(),
            ..Streaming::default()
        }),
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
    if conversation.stream != Stream::Blocks {
        arguments.push("--include-partial-messages".to_owned());
    }
    if let Some(schema) = &conversation.output_schema {
        arguments.push(format!("--json-schema={schema}"));
    }
    if !conversation.permissions.subagents() {
        arguments.push(format!("--disallowed-tools={}", SUBAGENT_TOOLS.join(",")));
    }
    arguments.extend(options(conversation));
    arguments
}

/// The options of a conversation, which its screen takes too.
pub(crate) fn options(conversation: &Conversation) -> Vec<String> {
    let options = [
        ("--resume", &conversation.resume),
        ("--append-system-prompt", &conversation.instructions),
        ("--model", &conversation.model),
        ("--effort", &conversation.effort),
    ];
    let given = options
        .into_iter()
        .filter_map(|(option, value)| Some((option, value.as_ref()?)));
    let mut args: Vec<String> = given
        .map(|(option, value)| format!("{option}={value}"))
        .collect();
    if conversation.fork && conversation.resume.is_some() {
        args.push("--fork-session".to_owned());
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
                    Value::Object(map)
                }
                McpServer::Http { url, headers } => {
                    let mut map = serde_json::Map::new();
                    map.insert("type".to_owned(), json!("http"));
                    map.insert("url".to_owned(), json!(url));
                    if !headers.is_empty() {
                        map.insert("headers".to_owned(), json!(headers));
                    }
                    Value::Object(map)
                }
            };
            servers.insert(name.clone(), entry);
        }
        let config = json!({"mcpServers": servers});
        args.push(format!("--mcp-config={config}"));
        args.push("--strict-mcp-config".to_owned());
    }
    args
}

/// Tools that start, message, list, or stop subagents and workflows in Claude Code.
const SUBAGENT_TOOLS: [&str; 6] = [
    "Agent",
    "Task",
    "TaskStop",
    "ListAgents",
    "SendMessage",
    "Workflow",
];

/// The action that the use of a tool stands for, or `None` for a tool that
/// acts on nothing outside the conversation.
pub(crate) fn action(tool: &str, input: &Value) -> Option<Action> {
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
        // planning, reading the instructions of a skill, emitting structured
        // output, and starting or stopping a subagent, whose own tools ask in
        // their turn when subagents are allowed.
        "ToolSearch" | "TodoWrite" | "EnterPlanMode" | "ExitPlanMode" | "Skill"
        | "StructuredOutput" => return None,
        _ if SUBAGENT_TOOLS.contains(&tool) => return None,
        "ReadMcpResourceTool" | "ListMcpResourcesTool" => {
            let server = text(input, "server");
            if server.is_empty() {
                Action::Other(tool.to_owned())
            } else {
                let kind = if tool == "ReadMcpResourceTool" {
                    "read_resource"
                } else {
                    "list_resources"
                };
                Action::Mcp {
                    server: server.to_owned(),
                    tool: kind.to_owned(),
                }
            }
        }
        tool => match tool
            .strip_prefix("mcp__")
            .and_then(|tool| tool.split_once("__"))
        {
            Some((server, mcp_tool)) if !server.is_empty() && !mcp_tool.is_empty() => Action::Mcp {
                server: server.to_owned(),
                tool: mcp_tool.to_owned(),
            },
            _ => Action::Other(tool.to_owned()),
        },
    })
}

/// The chat of the print mode, whose input is streamed too.
#[derive(Default)]
struct Streaming {
    /// Whether subagent tools (`Agent`, `TaskStop`) are allowed.
    subagents: bool,
    /// The input of each request for a permission that waits for its
    /// answer, by its id: allowing it gives that input back.
    asked: HashMap<String, Value>,
    /// The input of each `AskUserQuestion` request waiting for a reply, by id.
    questions: HashMap<String, Value>,
    /// How many messages were sent whose turn has not ended.
    working: u32,
    /// Whether the turn that runs was interrupted.
    interrupted: bool,
    /// How many interrupts were sent: each request needs an id of its own.
    interrupts: u64,
    /// Counter for outgoing mid-chat control requests (`set_model`, effort).
    controls: u64,
    /// The primary model reported by init or assistant messages, used to pick
    /// the right `modelUsage` entry for context window reporting.
    model: Option<String>,
    /// Whether any `text` block was emitted in the current turn.
    saw_text: bool,
    /// Whether an authentication failure was reported on an assistant message
    /// in the current turn.
    auth_error: bool,
}

impl Chat for Streaming {
    fn opening(&mut self) -> Vec<Value> {
        Vec::new()
    }

    fn send(&mut self, message: &Message) -> Vec<Value> {
        self.working += 1;
        let content: Vec<Value> = message
            .content
            .iter()
            .map(|block| match block {
                Content::Text(text) => json!({"type": "text", "text": text}),
                Content::Image { data, media_type } => json!({
                    "type": "image",
                    "source": {"type": "base64", "media_type": media_type, "data": data},
                }),
            })
            .collect();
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

    fn reply(
        &mut self,
        request: &str,
        answers: Option<&BTreeMap<String, Vec<String>>>,
    ) -> Vec<Value> {
        let Some(mut input) = self.questions.remove(request) else {
            return Vec::new();
        };
        let response = match answers {
            Some(answers) => {
                let mapped: serde_json::Map<String, Value> = answers
                    .iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.join(", "))))
                    .collect();
                if let Some(obj) = input.as_object_mut() {
                    obj.insert("answers".to_owned(), Value::Object(mapped));
                }
                json!({"behavior": "allow", "updatedInput": input})
            }
            None => json!({"behavior": "deny", "message": "The user declined to answer."}),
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

    fn set_model(&mut self, model: &str) -> Vec<Value> {
        self.controls += 1;
        vec![json!({
            "type": "control_request",
            "request_id": format!("model-{}", self.controls),
            "request": {"subtype": "set_model", "model": model},
        })]
    }

    fn set_effort(&mut self, effort: &str) -> Vec<Value> {
        self.controls += 1;
        vec![json!({
            "type": "control_request",
            "request_id": format!("effort-{}", self.controls),
            "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": effort}},
        })]
    }

    fn read(
        &mut self,
        message: &Value,
        events: &mut Vec<Event>,
        replies: &mut Vec<Value>,
        cancelled: &mut Vec<String>,
    ) {
        let id = text(message, "request_id");
        match text(message, "type") {
            "control_request" => {
                let request = &message["request"];
                if text(request, "subtype") == "can_use_tool" {
                    let (tool, input) = (text(request, "tool_name"), &request["input"]);
                    if tool == "AskUserQuestion" {
                        self.questions.insert(id.to_owned(), input.clone());
                        events.push(Event::Question {
                            id: id.to_owned(),
                            questions: questions_from_input(input),
                        });
                        return;
                    }
                    self.asked.insert(id.to_owned(), input.clone());
                    if SUBAGENT_TOOLS.contains(&tool) {
                        replies.extend(self.answer(id, self.subagents));
                        return;
                    }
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
                self.questions.remove(id);
                if !id.is_empty() {
                    cancelled.push(id.to_owned());
                }
            }
            kind => {
                hear(
                    message,
                    self.interrupted,
                    &mut self.model,
                    &mut self.saw_text,
                    &mut self.auth_error,
                    events,
                );
                if kind == "result" {
                    self.working = self.working.saturating_sub(1);
                    self.interrupted = false;
                    self.saw_text = false;
                    self.auth_error = false;
                    self.asked.clear();
                    self.questions.clear();
                }
            }
        }
    }
}

/// Reads one message of the program's output. `interrupted` says whether
/// the caller interrupted the turn it belongs to.
fn hear(
    message: &Value,
    interrupted: bool,
    model: &mut Option<String>,
    saw_text: &mut bool,
    auth_error: &mut bool,
    events: &mut Vec<Event>,
) {
    let blocks = || {
        message["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
    };
    match text(message, "type") {
        "system" if text(message, "subtype") == "init" => {
            let m = text(message, "model");
            if !m.is_empty() {
                *model = Some(m.to_owned());
            }
            events.push(Event::Conversation(text(message, "session_id").to_owned()));
        }
        "stream_event" => {
            let event = &message["event"];
            if text(event, "type") == "content_block_delta" {
                let delta = &event["delta"];
                match text(delta, "type") {
                    "text_delta" => {
                        let piece = text(delta, "text");
                        if !piece.is_empty() {
                            events.push(Event::TextDelta(piece.to_owned()));
                        }
                    }
                    "thinking_delta" => {
                        let piece = text(delta, "thinking");
                        if !piece.is_empty() {
                            events.push(Event::ThinkingDelta(piece.to_owned()));
                        }
                    }
                    _ => {}
                }
            }
        }
        "assistant" => {
            if text(message, "error") == "authentication_failed"
                || text(message, "api_error") == "no_credential"
            {
                *auth_error = true;
            }
            let m = text(&message["message"], "model");
            if !m.is_empty() {
                *model = Some(m.to_owned());
            }
            for block in blocks() {
                match text(block, "type") {
                    "text" => {
                        *saw_text = true;
                        events.push(Event::Text(text(block, "text").to_owned()));
                    }
                    // A block may hold a signature and no reasoning to show.
                    "thinking" if !text(block, "thinking").is_empty() => {
                        events.push(Event::Thinking(text(block, "thinking").to_owned()));
                    }
                    "tool_use" => {
                        let name = text(block, "name");
                        let input = &block["input"];
                        let action =
                            action(name, input).unwrap_or_else(|| Action::Other(name.to_owned()));
                        events.push(Event::ToolCall {
                            id: text(block, "id").to_owned(),
                            action,
                            name: name.to_owned(),
                            input: input.clone(),
                            diffs: diffs(name, input),
                        });
                        if name == "TodoWrite"
                            && let Some(plan) = plan_from_todos(input)
                        {
                            events.push(Event::Plan(plan));
                        }
                    }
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
        "result" => {
            if !*saw_text && !message["structured_output"].is_null() {
                events.push(Event::Text(message["structured_output"].to_string()));
            }
            events.push(Event::Usage(usage(message)));
            if let Some(ctx) = context(message, model.as_deref()) {
                events.push(Event::Context(ctx));
            }
            let failed = message["is_error"].as_bool().unwrap_or(false)
                || text(message, "subtype") != "success";
            events.push(Event::Ended(match (failed, interrupted) {
                (false, _) => End::Done,
                (true, true) => End::Interrupted,
                (true, false) => {
                    let first_error = message["errors"]
                        .as_array()
                        .and_then(|list| list.first())
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    // The reason is in `result`, then `errors[0]`, then `subtype`.
                    let reason = [
                        text(message, "result"),
                        first_error,
                        text(message, "subtype"),
                    ]
                    .into_iter()
                    .find(|reason| !reason.is_empty())
                    .unwrap_or_default()
                    .to_owned();
                    let session_not_found =
                        text(message, "startup_failure_reason") == "resume_target_not_found";
                    let api_error = text(message, "api_error");
                    let auth_required = *auth_error
                        || matches!(
                            api_error,
                            "no_credential" | "authentication_failed" | "invalid_api_key"
                        )
                        || message["api_error_status"].as_u64() == Some(401);
                    classify_failure(reason, false, session_not_found, auth_required)
                }
            }));
        }
        _ => events.push(Event::Other(message.clone())),
    }
}

/// Questions built from Claude Code's `AskUserQuestion` tool input.
fn questions_from_input(input: &Value) -> Vec<Question> {
    input["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| {
            let prompt = text(q, "question").to_owned();
            let id = match text(q, "id") {
                "" => prompt.clone(),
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
                .map(|opt| QuestionOption {
                    label: text(opt, "label").to_owned(),
                    description: opt["description"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                })
                .collect();
            Question {
                id,
                header,
                prompt,
                options,
                multi_select: q["multiSelect"].as_bool().unwrap_or(false),
                secret: false,
            }
        })
        .collect()
}

/// A plan built from Claude Code's `TodoWrite` tool input.
pub(crate) fn plan_from_todos(input: &Value) -> Option<Plan> {
    let todos = input["todos"].as_array()?;
    let steps = todos
        .iter()
        .map(|todo| Step {
            description: text(todo, "content").to_owned(),
            status: step_status(text(todo, "status")),
        })
        .collect();
    Some(Plan {
        explanation: None,
        steps,
    })
}

/// Context window occupancy from a Claude Code `result` message.
fn context(result: &Value, model: Option<&str>) -> Option<Context> {
    let models = result["modelUsage"].as_object()?;
    let size = model
        .and_then(|name| models.get(name))
        .and_then(|entry| entry["contextWindow"].as_u64())
        .filter(|&size| size > 0)
        .or_else(|| {
            models
                .values()
                .filter_map(|entry| entry["contextWindow"].as_u64())
                .find(|&size| size > 0)
        })?;
    let sum = |counts: &Value| {
        let count = |field: &str| counts[field].as_u64().unwrap_or(0);
        count("input_tokens")
            + count("cache_creation_input_tokens")
            + count("cache_read_input_tokens")
    };
    let last = result["usage"]["iterations"]
        .as_array()
        .and_then(|list| list.last());
    let used = match last {
        Some(iteration) => sum(iteration),
        None => {
            let fallback = sum(&result["usage"]);
            if fallback == 0 {
                return None;
            }
            fallback
        }
    };
    Some(Context { used, size })
}

/// File edits carried by a Claude Code tool call, if any.
pub(crate) fn diffs(tool: &str, input: &Value) -> Vec<Diff> {
    let path = text(input, "file_path");
    if path.is_empty() {
        return Vec::new();
    }
    match tool {
        "Edit" => vec![Diff {
            path: PathBuf::from(path),
            old: input["old_string"].as_str().map(str::to_owned),
            new: input["new_string"].as_str().map(str::to_owned),
            patch: None,
        }],
        "MultiEdit" => input["edits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|edit| Diff {
                path: PathBuf::from(path),
                old: edit["old_string"].as_str().map(str::to_owned),
                new: edit["new_string"].as_str().map(str::to_owned),
                patch: None,
            })
            .collect(),
        "Write" => vec![Diff {
            path: PathBuf::from(path),
            old: None,
            new: input["content"].as_str().map(str::to_owned),
            patch: None,
        }],
        _ => Vec::new(),
    }
}

/// The text of a tool's result, which is a text or a list of blocks.
pub(crate) fn output(content: &Value) -> String {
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

/// How Claude Code does an errand on the account of its home folder. A
/// sign-in shows a code on the page, which goes back to its program. A
/// sign-out also cancels the login on the servers of Anthropic.
pub(crate) fn errand(operation: Operation) -> Way {
    let (arguments, outcome): (&[&str], fn(&Heard, bool) -> _) = match operation {
        Operation::SignIn => (&["auth", "login"], account::signed_in),
        // The report of the usage of the plan, which takes no turn and no
        // token.
        Operation::Read => (
            &[
                "--print",
                "/usage",
                "--output-format=stream-json",
                "--verbose",
            ],
            read_account,
        ),
        Operation::SignOut => (&["auth", "logout"], account::signed_out),
    };
    Way {
        arguments: arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect(),
        opening: Vec::new(),
        typed: false,
        outcome,
    }
}

/// The account, from the report of the usage of its plan, which a home
/// that is signed out does not get.
fn read_account(heard: &Heard, succeeded: bool) -> Result<Outcome, String> {
    let messages = heard
        .lines
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let mut reports =
        messages.filter_map(|mut message| message.get_mut("usage_report").map(Value::take));
    match reports.next() {
        None if succeeded => Ok(Outcome::SignedOut),
        None => Err(heard.reason()),
        // It reports none when it cannot reach its servers.
        Some(report) => match report["rate_limits"]["limits"].as_array() {
            Some(limits) => Ok(Outcome::Limits(limits.iter().filter_map(limit).collect())),
            None => Err("Claude Code could not read the limits of the plan".to_owned()),
        },
    }
}

/// One limit of the plan, as the report of its usage gives it.
fn limit(reported: &Value) -> Option<Limit> {
    let scope = &reported["scope"];
    let names = [&scope["model"], &scope["surface"]].into_iter();
    let covers = names
        .filter_map(|named| named["display_name"].as_str())
        .next();
    let kind = text(reported, "kind");
    Some(Limit {
        covers: covers.map(str::to_owned),
        // A session is the window of five hours.
        window_minutes: match kind {
            "session" => Some(5 * 60),
            _ if kind.starts_with("weekly") => Some(7 * 24 * 60),
            _ => None,
        },
        used: reported["percent"].as_f64()? / 100.0,
        resets_at: reported["resets_at"].as_str().and_then(account::seconds),
    })
}
