//! What a chat owes its program whatever the program writes: one answer to
//! each request that waits for one, and no turn for a thread that is not
//! open. The messages are written by hand here, since the real CLIs do not
//! send them on demand.

use std::collections::BTreeMap;
use std::path::Path;

use agent::{
    Action, Cli, Content, Context, Conversation, Covers, Decision, Diff, End, Event, McpServer,
    Message, Mode, Permissions, Plan, Question, QuestionOption, Rule, Ruling, Session, Step,
    StepStatus, Stream, Usage,
};
use serde_json::{Value, json};

/// The folder of the conversations here.
const FOLDER: &str = "/work";

/// A chat that has no rule: the caller is asked for everything.
fn chat(cli: Cli) -> Session {
    Session::new(cli, Mode::Chat, &Conversation::default(), Path::new(FOLDER))
}

/// The messages in bytes that a session wrote.
fn messages(written: &[u8]) -> Vec<Value> {
    let lines = str::from_utf8(written).unwrap().lines();
    lines
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Gives a session one message of its program. Returns the events, and
/// the messages the session writes back.
fn read(session: &mut Session, message: Value) -> (Vec<Event>, Vec<Value>) {
    let reading = session.read(format!("{message}\n").as_bytes());
    (reading.events, messages(&reading.reply))
}

fn asks(events: &[Event]) -> Vec<&str> {
    let ids = events.iter().filter_map(|event| match event {
        Event::Permission { id, .. } => Some(id.as_str()),
        _ => None,
    });
    ids.collect()
}

#[test]
fn each_request_of_claude_code_gets_one_answer() {
    let mut session = chat(Cli::ClaudeCode);
    let ask = |id: &str| {
        let request =
            json!({"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": id}});
        json!({"type": "control_request", "request_id": id, "request": request})
    };

    // A permission is answered when the caller decides, and once.
    let (events, replies) = read(&mut session, ask("a"));
    assert_eq!((asks(&events), replies), (vec!["a"], vec![]));
    let allowed = json!({"behavior": "allow", "updatedInput": {"command": "a"}});
    let response = json!({"subtype": "success", "request_id": "a", "response": allowed});
    assert_eq!(
        messages(&session.answer("a", Decision::Allow)),
        [json!({"type": "control_response", "response": response})]
    );
    assert!(session.answer("a", Decision::Allow).is_empty());
    let (events, _) = read(&mut session, ask("b"));
    assert_eq!(asks(&events), ["b"]);
    let denied = &messages(&session.answer("b", Decision::Deny))[0]["response"];
    assert_eq!(denied["request_id"], "b");
    assert_eq!(denied["response"]["behavior"], "deny");

    // Neither a request the program took back nor one it never made is
    // answered.
    read(&mut session, ask("c"));
    read(
        &mut session,
        json!({"type": "control_cancel_request", "request_id": "c"}),
    );
    assert!(session.answer("c", Decision::Allow).is_empty());
    assert!(session.answer("d", Decision::Allow).is_empty());

    // A request that is not for a permission is refused at once.
    let request =
        json!({"type": "control_request", "request_id": "e", "request": {"subtype": "new"}});
    let (events, replies) = read(&mut session, request.clone());
    assert_eq!(events, [Event::Other(request)]);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["response"]["subtype"], "error");
    assert_eq!(replies[0]["response"]["request_id"], "e");
}

#[test]
fn each_request_of_codex_gets_one_answer() {
    let mut session = chat(Cli::Codex);
    session.opening();
    let ask = |id: Value, method: &str| json!({"id": id, "method": method, "params": {"permissions": {"network": true}}});
    let command = "item/commandExecution/requestApproval";

    // A permission is answered when the caller decides, and once, under
    // the id of its request, a number or a text.
    let (events, replies) = read(&mut session, ask(json!(7), command));
    assert_eq!((asks(&events), replies), (vec!["7"], vec![]));
    assert_eq!(
        messages(&session.answer("7", Decision::Allow)),
        [json!({"id": 7, "result": {"decision": "accept"}})]
    );
    assert!(session.answer("7", Decision::Allow).is_empty());
    let (events, _) = read(
        &mut session,
        ask(json!("x"), "item/fileChange/requestApproval"),
    );
    let id = asks(&events)[0].to_owned();
    assert_eq!(
        messages(&session.answer(&id, Decision::Deny)),
        [json!({"id": "x", "result": {"decision": "decline"}})]
    );

    // Permissions that would last are given for the turn, or not at all.
    for (id, decision, granted) in [
        (8, Decision::Allow, json!({"network": true})),
        (9, Decision::Deny, json!({})),
    ] {
        read(
            &mut session,
            ask(json!(id), "item/permissions/requestApproval"),
        );
        assert_eq!(
            messages(&session.answer(&id.to_string(), decision)),
            [json!({"id": id, "result": {"permissions": granted, "scope": "turn"}})]
        );
    }

    // Neither a request the server took back nor one it never made is
    // answered.
    read(&mut session, ask(json!(10), command));
    let resolved = json!({"method": "serverRequest/resolved", "params": {"requestId": 10}});
    read(&mut session, resolved);
    assert!(session.answer("10", Decision::Allow).is_empty());
    assert!(session.answer("11", Decision::Allow).is_empty());

    // A request that is not for a permission is refused at once.
    let request = ask(json!(12), "item/tool/call");
    let (events, replies) = read(&mut session, request.clone());
    assert_eq!(events, [Event::Other(request)]);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], 12);
    assert_eq!(replies[0]["error"]["code"], -32601);
}

/// Codex takes a turn in an open thread only. Messages that come before
/// are held, and when the thread does not open they are dropped with the
/// interrupt that waited for them: the caller is told, and nothing is
/// written.
#[test]
fn nothing_is_asked_of_a_codex_thread_that_did_not_open() {
    let mut session = chat(Cli::Codex);
    let opening = messages(&session.opening());
    let open = &opening[2];
    assert_eq!(open["method"], "thread/start");
    assert!(session.message("first").is_empty());
    assert!(session.message("second").is_empty());
    assert!(session.interrupt().is_empty());

    let (events, replies) = read(&mut session, json!({"id": opening[0]["id"], "result": {}}));
    assert_eq!((events, replies), (vec![], vec![]));
    let refusal = json!({"id": open["id"], "error": {"code": -32600, "message": "no"}});
    let (events, replies) = read(&mut session, refusal);
    assert_eq!(events, [Event::Ended(End::Failed("no".to_owned()))]);
    assert_eq!(replies, Vec::<Value>::new());
    assert!(!session.busy());
    assert!(session.message("after").is_empty());
    assert!(!session.busy());
}

/// An interrupt that waits for a turn is for that turn. When the turn does
/// not come, the next one is not stopped in its place.
#[test]
fn an_interrupt_for_a_codex_turn_that_never_came_stops_no_other() {
    let mut session = chat(Cli::Codex);
    let opening = messages(&session.opening());
    read(
        &mut session,
        json!({"id": opening[2]["id"], "result": {"thread": {"id": "thread"}}}),
    );
    let turn = &messages(&session.message("first"))[0];
    assert_eq!(turn["method"], "turn/start");
    assert!(session.interrupt().is_empty());
    let refusal = json!({"id": turn["id"], "error": {"code": -32600, "message": "no"}});
    let (events, _) = read(&mut session, refusal);
    assert_eq!(events, [Event::Ended(End::Failed("no".to_owned()))]);

    assert_eq!(messages(&session.message("second")).len(), 1);
    let started = json!({"method": "turn/started", "params": {"turn": {"id": "turn"}}});
    let (_, replies) = read(&mut session, started);
    assert_eq!(replies, Vec::<Value>::new());
    // Once it runs, it is stopped when the caller asks.
    let interrupt = &messages(&session.interrupt())[0];
    assert_eq!(
        interrupt["params"],
        json!({"threadId": "thread", "turnId": "turn"})
    );
}

/// Opens the session of an Antigravity chat, whose one setting is the mode
/// that asks, and has the program take it. Returns what the session wrote.
fn open_antigravity(session: &mut Session) -> Vec<Value> {
    let opening = messages(&session.opening());
    assert_eq!(opening[1]["method"], "session/new");
    let opened = json!({"jsonrpc": "2.0", "id": opening[1]["id"], "result": {"sessionId": "s"}});
    let (_, settings) = read(session, opened);
    assert_eq!(settings.len(), 1);
    assert_eq!(
        settings[0]["params"],
        json!({"sessionId": "s", "configId": "mode", "value": "default"})
    );
    let (_, released) = read(
        session,
        json!({"jsonrpc": "2.0", "id": settings[0]["id"], "result": {}}),
    );
    released
}

/// A request of Antigravity for a permission, with these kinds of option.
fn ask_antigravity(id: Value, kinds: &[&str]) -> Value {
    let options: Vec<Value> = kinds
        .iter()
        .map(|kind| json!({"optionId": format!("the-{kind}"), "kind": kind}))
        .collect();
    let call =
        json!({"toolCallId": "call", "name": "run_command", "rawInput": {"CommandLine": "ls"}});
    let params = json!({"sessionId": "s", "toolCall": call, "options": options});
    json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": params})
}

#[test]
fn each_request_of_antigravity_gets_one_answer() {
    let mut session = chat(Cli::Antigravity);
    open_antigravity(&mut session);
    let all = ["allow_always", "allow_once", "reject_always", "reject_once"];

    // The answer is the option that holds for this once, under the id of the
    // request, and it is given once.
    let (events, replies) = read(&mut session, ask_antigravity(json!(7), &all));
    assert_eq!((asks(&events), replies), (vec!["7"], vec![]));
    let chosen = |option: &str| json!({"outcome": {"outcome": "selected", "optionId": option}});
    assert_eq!(
        messages(&session.answer("7", Decision::Allow)),
        [json!({"jsonrpc": "2.0", "id": 7, "result": chosen("the-allow_once")})]
    );
    assert!(session.answer("7", Decision::Allow).is_empty());
    let (events, _) = read(&mut session, ask_antigravity(json!("x"), &all));
    let id = asks(&events)[0].to_owned();
    assert_eq!(
        messages(&session.answer(&id, Decision::Deny)),
        [json!({"jsonrpc": "2.0", "id": "x", "result": chosen("the-reject_once")})]
    );

    // Without such an option, nothing is chosen: one that holds for ever is
    // not the caller's choice.
    read(
        &mut session,
        ask_antigravity(json!(8), &["allow_always", "reject_once"]),
    );
    assert_eq!(
        messages(&session.answer("8", Decision::Allow)),
        [json!({"jsonrpc": "2.0", "id": 8, "result": {"outcome": {"outcome": "cancelled"}}})]
    );

    // A request the program gave up with its turn is not answered.
    let turn = &messages(&session.message("go"))[0];
    read(&mut session, ask_antigravity(json!(9), &all));
    let ended = json!({"jsonrpc": "2.0", "id": turn["id"], "result": {"stopReason": "cancelled"}});
    let (events, _) = read(&mut session, ended);
    assert_eq!(
        events,
        [
            Event::Cancelled {
                request: "9".into()
            },
            Event::Ended(End::Interrupted),
        ]
    );
    assert!(session.answer("9", Decision::Allow).is_empty());

    // A request that is not for a permission is refused at once.
    let request = json!({"jsonrpc": "2.0", "id": 10, "method": "fs/read_text_file", "params": {}});
    let (events, replies) = read(&mut session, request.clone());
    assert_eq!(events, [Event::Other(request)]);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], 10);
    assert_eq!(replies[0]["error"]["code"], -32601);
}

/// Antigravity takes a message once its session is open and set as the
/// caller asked. A message and an interrupt that come before wait, and go
/// in that order. When a setting is refused, the session is not the one the
/// caller asked for: nothing is sent to it, and the caller is told.
#[test]
fn an_antigravity_session_takes_messages_once_it_is_as_the_caller_asked() {
    let mut session = chat(Cli::Antigravity);
    assert!(session.message("first").is_empty());
    assert!(session.interrupt().is_empty());
    let released = open_antigravity(&mut session);
    let methods: Vec<&str> = released
        .iter()
        .filter_map(|sent| sent["method"].as_str())
        .collect();
    assert_eq!(methods, ["session/prompt", "session/cancel"]);
    assert_eq!(released[0]["params"]["prompt"][0]["text"], "first");

    let mut session = chat(Cli::Antigravity);
    let opening = messages(&session.opening());
    assert!(session.message("first").is_empty());
    let opened = json!({"jsonrpc": "2.0", "id": opening[1]["id"], "result": {"sessionId": "s"}});
    let (_, settings) = read(&mut session, opened);
    let refusal = json!({"jsonrpc": "2.0", "id": settings[0]["id"], "error": {"code": -32602, "message": "no"}});
    let (events, replies) = read(&mut session, refusal);
    assert_eq!(events, [Event::Ended(End::Failed("no".to_owned()))]);
    assert_eq!(replies, Vec::<Value>::new());
    assert!(!session.busy());
    assert!(session.message("second").is_empty());
    assert!(!session.busy());
}

/// Antigravity sends what the agent writes and thinks in pieces, and marks
/// no end. Each comes as one event, before whatever the agent does next.
#[test]
fn what_antigravity_sends_in_pieces_comes_whole_and_in_order() {
    let mut session = chat(Cli::Antigravity);
    open_antigravity(&mut session);
    let turn = &messages(&session.message("go"))[0];
    let update = |update: Value| {
        let params = json!({"sessionId": "s", "update": update});
        json!({"jsonrpc": "2.0", "method": "session/update", "params": params})
    };
    let piece = |kind: &str, text: &str| {
        update(json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}}))
    };
    let shown = json!([{"type": "content", "content": {"type": "text", "text": "out"}}]);
    let call = json!({"sessionUpdate": "tool_call", "toolCallId": "t", "name": "run_command", "rawInput": {}});
    let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "completed", "content": shown});
    let ended = json!({"jsonrpc": "2.0", "id": turn["id"], "result": {"stopReason": "end_turn"}});
    let written = [
        piece("agent_thought_chunk", "th"),
        piece("agent_thought_chunk", "ink"),
        piece("agent_message_chunk", "he"),
        piece("agent_message_chunk", "llo"),
        update(call),
        update(done),
        piece("agent_message_chunk", "bye"),
        ended,
    ];
    let mut events = Vec::new();
    for message in written {
        events.extend(read(&mut session, message).0);
    }
    assert_eq!(
        events,
        [
            Event::Thinking("think".to_owned()),
            Event::Text("hello".to_owned()),
            Event::ToolCall {
                id: "t".to_owned(),
                action: Action::Other("run_command".to_owned()),
                name: "run_command".to_owned(),
                input: json!({}),
                diffs: Vec::new(),
            },
            Event::ToolResult {
                id: "t".to_owned(),
                output: "out".to_owned(),
                failed: false,
            },
            Event::Text("bye".to_owned()),
            Event::Ended(End::Done),
        ]
    );
}

/// A one-shot run over a chat protocol: nobody answers, so what the agent
/// asks for is denied at once and the caller is not asked. The caller is
/// told to close the program's input when the turn has ended, not before,
/// since the program reads its answers there.
#[test]
fn a_one_shot_run_over_a_chat_denies_what_is_asked_and_ends_its_input_with_the_turn() {
    let conversation = Conversation::default();
    let folder = Path::new(FOLDER);
    let mut session = Session::new(Cli::Antigravity, Mode::OneShot, &conversation, folder);
    assert!(session.message("prompt").is_empty());
    let turn = &open_antigravity(&mut session)[0];
    assert_eq!(turn["method"], "session/prompt");
    assert!(!session.done_writing());

    let all = ["allow_once", "reject_once"];
    let (events, replies) = read(&mut session, ask_antigravity(json!(3), &all));
    assert_eq!(events, []);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], 3);
    assert_eq!(
        replies[0]["result"]["outcome"]["optionId"],
        "the-reject_once"
    );
    assert!(!session.done_writing());
    assert!(session.interrupt().is_empty());

    let ended = json!({"jsonrpc": "2.0", "id": turn["id"], "result": {"stopReason": "end_turn"}});
    let (events, _) = read(&mut session, ended);
    assert_eq!(events, [Event::Ended(End::Done)]);
    assert!(session.done_writing());
}

/// Allowing a request from now on allows the same action for the rest of
/// the session: it is not asked again. Each CLI is given its plain allow,
/// and never one of its own that would outlast the run.
#[test]
fn allowing_from_now_on_allows_the_same_action_without_asking() {
    let mut session = chat(Cli::ClaudeCode);
    let ask = |id: &str, command: &str| {
        let request = json!({
            "subtype": "can_use_tool",
            "tool_name": "Bash",
            "input": {"command": command},
            "permission_suggestions": [{"type": "addRules", "destination": "localSettings"}],
        });
        json!({"type": "control_request", "request_id": id, "request": request})
    };
    read(&mut session, ask("a", "echo hi"));
    let answer = messages(&session.answer("a", Decision::AllowAlways));
    let allowed = json!({"behavior": "allow", "updatedInput": {"command": "echo hi"}});
    assert_eq!(answer[0]["response"]["response"], allowed);
    let (events, replies) = read(&mut session, ask("b", "echo hi"));
    assert_eq!(events, []);
    assert_eq!(replies[0]["response"]["response"], allowed);
    let (events, replies) = read(&mut session, ask("c", "echo ho"));
    assert_eq!((asks(&events), replies), (vec!["c"], vec![]));

    let mut session = chat(Cli::Codex);
    session.opening();
    let method = "item/commandExecution/requestApproval";
    let params = json!({"command": "ls", "availableDecisions": ["accept", "acceptForSession"]});
    read(
        &mut session,
        json!({"id": 1, "method": method, "params": params}),
    );
    assert_eq!(
        messages(&session.answer("1", Decision::AllowAlways)),
        [json!({"id": 1, "result": {"decision": "accept"}})]
    );

    let mut session = chat(Cli::Antigravity);
    open_antigravity(&mut session);
    let kinds = ["allow_once", "allow_always", "reject_once"];
    read(&mut session, ask_antigravity(json!(7), &kinds));
    let answer = messages(&session.answer("7", Decision::AllowAlways));
    let once = json!({"outcome": "selected", "optionId": "the-allow_once"});
    assert_eq!(answer[0]["result"]["outcome"], once);

    // An action that names nothing would stand for all of its kind: it is
    // allowed this once, and asked again.
    let mut session = chat(Cli::Antigravity);
    open_antigravity(&mut session);
    let ask = |id: u64, call: Value| {
        let options = json!([{"optionId": "once", "kind": "allow_once"}]);
        let params = json!({"sessionId": "s", "toolCall": call, "options": options});
        json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": params})
    };
    let unnamed = [
        json!({"toolCallId": "t", "kind": "execute", "rawInput": {"CommandLine": "ls"}}),
        json!({"toolCallId": "t", "kind": "other", "title": "draw"}),
    ];
    for (id, call) in unnamed.into_iter().enumerate() {
        let id = id as u64 * 2;
        read(&mut session, ask(id, call.clone()));
        session.answer(&id.to_string(), Decision::AllowAlways);
        let (events, _) = read(&mut session, ask(id + 1, call));
        assert_eq!(asks(&events), [(id + 1).to_string()]);
    }
}

/// Each CLI is set to ask before everything, whatever the permissions, and
/// to search the web or spawn subagents only when they allow it.
#[test]
fn each_cli_is_set_to_ask_before_everything() {
    let session = |cli, search, subagents| {
        let permissions = Permissions::Restricted {
            rules: Vec::new(),
            search,
            subagents,
        };
        let conversation = Conversation {
            permissions,
            ..Conversation::default()
        };
        Session::new(cli, Mode::OneShot, &conversation, Path::new(FOLDER))
    };

    // Claude Code: a rule that asks before any tool, the program asks the
    // session, the settings of the folder are not loaded, and subagent tools
    // are disallowed unless `subagents` is `true`.
    let claude = session(Cli::ClaudeCode, false, false);
    for argument in [
        r#"--settings={"permissions":{"ask":["*"]}}"#,
        "--setting-sources=user",
        "--permission-prompt-tool=stdio",
        "--disallowed-tools=Agent,Task,TaskStop,ListAgents,SendMessage,Workflow",
    ] {
        let given = claude.arguments().iter().any(|given| given == argument);
        assert!(given, "{argument}");
    }
    assert!(claude.files().is_empty());
    let claude_sub = session(Cli::ClaudeCode, false, true);
    assert!(
        !claude_sub
            .arguments()
            .iter()
            .any(|given| given.starts_with("--disallowed-tools"))
    );

    // Codex: its policy for a folder it does not trust, no sandbox, and
    // `web_search` / `features` toggled by `search` and `subagents`.
    let thread = |search, subagents| {
        let opening = messages(&session(Cli::Codex, search, subagents).opening());
        let thread = opening
            .into_iter()
            .find(|message| message["method"] == "thread/start");
        thread.expect("the thread is opened")["params"].clone()
    };
    let params = thread(false, false);
    assert_eq!(params["approvalPolicy"], "untrusted");
    assert_eq!(params["sandbox"], "danger-full-access");
    assert_eq!(params["config"]["web_search"], "disabled");
    assert_eq!(
        params["config"]["features"],
        json!({"multi_agent": false, "multi_agent_v2": false})
    );
    assert_eq!(thread(true, true)["config"], Value::Null);

    // Antigravity: files of its home folder, with hooks that stop web search,
    // subagent tools, `schedule`, and `manage_task` `send_input` when restricted.
    let files_for = |permissions: Permissions| {
        let conversation = Conversation {
            permissions,
            ..Conversation::default()
        };
        let session = Session::new(
            Cli::Antigravity,
            Mode::OneShot,
            &conversation,
            Path::new(FOLDER),
        );
        session
            .files()
            .iter()
            .map(|(path, content)| {
                let content: Value = serde_json::from_slice(content).unwrap();
                (path.to_str().unwrap().to_owned(), content)
            })
            .collect::<Vec<_>>()
    };
    let files = |search, subagents| {
        files_for(Permissions::Restricted {
            rules: Vec::new(),
            search,
            subagents,
        })
    };
    let denied = files(false, false);
    let settings = ".gemini/antigravity-cli/settings.json";
    assert_eq!(
        denied[0],
        (settings.to_owned(), json!({"toolPermission": "strict"}))
    );
    assert_eq!(denied[1].0, ".gemini/config/hooks.json");
    let hook = &denied[1].1["no-web-search"]["PreToolUse"][0];
    assert_eq!(hook["matcher"], "search_web");
    let command = hook["hooks"][0]["command"].as_str().unwrap();
    let said = command
        .strip_prefix("echo '")
        .and_then(|said| said.strip_suffix('\''));
    let said: Value = serde_json::from_str(said.unwrap()).unwrap();
    assert_eq!(said["decision"], "deny");
    let sub_hook = &denied[1].1["no-subagents"]["PreToolUse"][0];
    assert_eq!(
        sub_hook["matcher"],
        "invoke_subagent|manage_subagents|send_message|define_subagent|run_workflow|swarm"
    );
    let sched_hook = &denied[1].1["no-schedule"]["PreToolUse"][0];
    assert_eq!(sched_hook["matcher"], "schedule");
    let task_hook = &denied[1].1["no-task-input"]["PreToolUse"][0];
    assert_eq!(task_hook["matcher"], "manage_task");
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let task_cmd = task_hook["hooks"][0]["command"].as_str().unwrap();
        let run_hook = |payload: &str| -> Value {
            let mut child = Command::new("/bin/sh")
                .args(["-c", task_cmd])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.as_bytes())
                .unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success());
            serde_json::from_slice(&out.stdout).unwrap()
        };
        assert_eq!(
            run_hook(
                r#"{"toolCall":{"name":"manage_task","args":{"Action":"send_input","Input":"y"}}}"#
            )["decision"],
            "deny"
        );
        assert_eq!(
            run_hook(r#"{"toolCall":{"name":"manage_task","args":{"action": "send_input"}}}"#)["decision"],
            "deny"
        );
        assert_eq!(
            run_hook(
                r#"{"toolCall":{"name":"manage_task","args":{"Action":"status","TaskId":"t1"}}}"#
            ),
            json!({})
        );
    }
    let restricted_open = files(true, true);
    assert!(restricted_open[1].1.get("no-web-search").is_none());
    assert!(restricted_open[1].1.get("no-subagents").is_none());
    assert!(restricted_open[1].1.get("no-schedule").is_some());
    assert!(restricted_open[1].1.get("no-task-input").is_some());
    assert_eq!(files_for(Permissions::Everything)[1].1, json!({}));
}

/// What the rules allow or deny is answered at once, by the action that each
/// CLI's request stands for, and only the rest is asked. A tool that acts on
/// nothing outside the conversation is allowed whatever the rules.
#[test]
fn the_rules_answer_each_cli_by_the_action_it_asks_for() {
    let rule = |covers, decision| Rule { covers, decision };
    let git_status = vec!["git".to_owned(), "status".to_owned()];
    let permissions = Permissions::Restricted {
        rules: vec![
            rule(Covers::Read(Some(".".into())), Ruling::Allow),
            rule(Covers::Read(Some("secrets".into())), Ruling::Deny),
            rule(Covers::Write(Some("secrets".into())), Ruling::Deny),
            rule(Covers::Command(Some(git_status)), Ruling::Allow),
            rule(
                Covers::Mcp {
                    server: Some("my_db".into()),
                    tool: Some("query".into()),
                },
                Ruling::Allow,
            ),
            rule(
                Covers::Mcp {
                    server: Some("my_db".into()),
                    tool: Some("read_resource".into()),
                },
                Ruling::Allow,
            ),
            rule(
                Covers::Mcp {
                    server: Some("my_db".into()),
                    tool: Some("drop".into()),
                },
                Ruling::Deny,
            ),
        ],
        search: false,
        subagents: false,
    };
    let conversation = Conversation {
        mcp_servers: std::collections::BTreeMap::from([(
            "my_db".to_owned(),
            agent::McpServer::Stdio {
                command: "db-mcp".to_owned(),
                args: Vec::new(),
                env: std::collections::BTreeMap::new(),
            },
        )]),
        permissions,
        ..Conversation::default()
    };
    let session = |cli| Session::new(cli, Mode::Chat, &conversation, Path::new(FOLDER));
    // Reads a request, and checks that it is answered at once with this,
    // or asked when nothing is expected.
    let check = |session: &mut Session, request: Value, answered: Option<Value>| {
        let (events, replies) = read(session, request.clone());
        match answered {
            Some(answer) => {
                assert_eq!(events, [], "{request}");
                assert_eq!(replies, [answer], "{request}");
            }
            None => {
                assert_eq!(asks(&events).len(), 1, "{request}");
                assert_eq!(replies, Vec::<Value>::new(), "{request}");
            }
        }
    };

    let mut claude = session(Cli::ClaudeCode);
    let ask = |id: &str, tool: &str, input: Value| {
        let request = json!({"subtype": "can_use_tool", "tool_name": tool, "input": input});
        json!({"type": "control_request", "request_id": id, "request": request})
    };
    let answer = |id: &str, behavior: &str, input: Value| {
        let mut response = json!({"behavior": behavior});
        match behavior {
            "allow" => response["updatedInput"] = input,
            _ => response["message"] = json!("This action was denied."),
        }
        let response = json!({"subtype": "success", "request_id": id, "response": response});
        Some(json!({"type": "control_response", "response": response}))
    };
    for (id, tool, input, behavior) in [
        (
            "a",
            "Read",
            json!({"file_path": "/work/notes.md"}),
            Some("allow"),
        ),
        (
            "b",
            "Read",
            json!({"file_path": "/work/secrets/key"}),
            Some("deny"),
        ),
        ("c", "Grep", json!({"pattern": "key"}), Some("deny")),
        (
            "d",
            "Bash",
            json!({"command": "git status --short"}),
            Some("allow"),
        ),
        (
            "e",
            "Bash",
            json!({"command": "git status && rm -r build"}),
            None,
        ),
        ("f", "WebSearch", json!({"query": "plover"}), Some("deny")),
        (
            "g",
            "ToolSearch",
            json!({"query": "select:WebFetch"}),
            Some("allow"),
        ),
        ("h", "Write", json!({"file_path": "/work/notes.md"}), None),
        ("i", "mcp__docs__search", json!({}), None),
        ("j", "mcp__my_db__query", json!({}), Some("allow")),
        ("k", "mcp__my_db__drop", json!({}), Some("deny")),
        (
            "l",
            "ReadMcpResourceTool",
            json!({"server": "my_db", "uri": "db://schema"}),
            Some("allow"),
        ),
        ("m", "ListMcpResourcesTool", json!({}), None),
        ("n", "Agent", json!({"prompt": "help"}), Some("deny")),
    ] {
        let answered = behavior.and_then(|behavior| answer(id, behavior, input.clone()));
        check(&mut claude, ask(id, tool, input), answered);
    }

    let mut codex = session(Cli::Codex);
    codex.opening();
    // A change names its files, and where it moves one.
    let moved = json!({"path": "/work/notes.md", "kind": {"type": "update", "move_path": "/work/secrets/notes.md"}});
    for (id, change) in [("i1", json!({"path": "/work/secrets/key"})), ("i2", moved)] {
        let change = json!({"type": "fileChange", "id": id, "changes": [change]});
        read(
            &mut codex,
            json!({"method": "item/started", "params": {"item": change}}),
        );
    }
    let ask = |id: u64, method: &str, params: Value| json!({"id": id, "method": method, "params": params});
    let decided =
        |id: u64, decision: &str| Some(json!({"id": id, "result": {"decision": decision}}));
    let command = "item/commandExecution/requestApproval";
    let shell = |line: &str| json!({"command": format!("/usr/bin/zsh -lc '{line}'")});
    check(
        &mut codex,
        ask(1, command, shell("git status")),
        decided(1, "accept"),
    );
    check(&mut codex, ask(2, command, shell("git push")), None);
    let changes = ask(
        3,
        "item/fileChange/requestApproval",
        json!({"itemId": "i1"}),
    );
    check(&mut codex, changes, decided(3, "decline"));
    let move_in = ask(
        4,
        "item/fileChange/requestApproval",
        json!({"itemId": "i2"}),
    );
    check(&mut codex, move_in, decided(4, "decline"));

    let mut antigravity = session(Cli::Antigravity);
    open_antigravity(&mut antigravity);
    let ask = |id: u64, call: Value| {
        let options = json!([
            {"optionId": "once", "kind": "allow_once"},
            {"optionId": "no", "kind": "reject_once"},
        ]);
        let params = json!({"sessionId": "s", "toolCall": call, "options": options});
        json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": params})
    };
    let chosen = |id: u64, option: &str| {
        let outcome = json!({"outcome": "selected", "optionId": option});
        Some(json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}))
    };
    let named =
        |name: &str, input: Value| json!({"toolCallId": "t", "name": name, "rawInput": input});
    let command = named("run_command", json!({"CommandLine": "git status"}));
    check(&mut antigravity, ask(1, command), chosen(1, "once"));
    let secret = named("read_file", json!({"Path": "/work/secrets/key"}));
    check(&mut antigravity, ask(2, secret), chosen(2, "no"));
    let subagent = named("invoke_subagent", json!({}));
    check(&mut antigravity, ask(3, subagent.clone()), chosen(3, "no"));
    // When `subagents` is enabled, subagent tools are allowed at once.
    let mut with_subagents_claude = Session::new(
        Cli::ClaudeCode,
        Mode::Chat,
        &Conversation {
            permissions: Permissions::Restricted {
                rules: Vec::new(),
                search: false,
                subagents: true,
            },
            ..Conversation::default()
        },
        Path::new(FOLDER),
    );
    check(
        &mut with_subagents_claude,
        json!({
            "type": "control_request",
            "request_id": "s1",
            "request": {"subtype": "can_use_tool", "tool_name": "Agent", "input": {}}
        }),
        answer("s1", "allow", json!({})),
    );
    let mut with_subagents_agy = Session::new(
        Cli::Antigravity,
        Mode::Chat,
        &Conversation {
            permissions: Permissions::Restricted {
                rules: Vec::new(),
                search: false,
                subagents: true,
            },
            ..Conversation::default()
        },
        Path::new(FOLDER),
    );
    open_antigravity(&mut with_subagents_agy);
    check(
        &mut with_subagents_agy,
        ask(30, subagent),
        chosen(30, "once"),
    );
    let image = json!({"toolCallId": "t", "name": "generate_image", "kind": "other"});
    check(&mut antigravity, ask(4, image), None);

    // Tools not known by name fall back to their kind, locations, and input.
    let call = |kind: &str, more: Value| {
        let mut call = json!({"toolCallId": "t", "kind": kind, "title": "something"});
        call.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        call
    };
    let place = |path: &str| json!({"locations": [{"path": path}]});
    check(
        &mut antigravity,
        ask(5, call("read", place("/work/a"))),
        chosen(5, "once"),
    );
    check(
        &mut antigravity,
        ask(6, call("edit", place("/work/secrets/a"))),
        chosen(6, "no"),
    );
    let status = json!({"rawInput": {"command": "git status"}});
    check(
        &mut antigravity,
        ask(7, call("execute", status)),
        chosen(7, "once"),
    );
    // What it does not say is asked.
    check(&mut antigravity, ask(8, call("execute", json!({}))), None);
    check(&mut antigravity, ask(9, call("read", json!({}))), None);
    check(
        &mut antigravity,
        ask(10, call("think", json!({}))),
        chosen(10, "once"),
    );
    // Antigravity MCP calls (`call_mcp_tool`, `read_resource`, `list_resources`,
    // and prefixed `mcp_<server>_<tool>` / `mcp:<server>:<tool>`).
    let mcp_call = named(
        "call_mcp_tool",
        json!({"ServerName": "my_db", "ToolName": "query", "Arguments": {}}),
    );
    check(&mut antigravity, ask(11, mcp_call), chosen(11, "once"));
    let mcp_drop = named(
        "call_mcp_tool",
        json!({"ServerName": "my_db", "ToolName": "drop", "Arguments": {}}),
    );
    check(&mut antigravity, ask(12, mcp_drop), chosen(12, "no"));
    let mcp_res = named(
        "read_resource",
        json!({"ServerName": "my_db", "Uri": "db://schema"}),
    );
    check(&mut antigravity, ask(13, mcp_res), chosen(13, "once"));
    let mcp_list = named("list_resources", json!({"ServerName": "my_db"}));
    check(&mut antigravity, ask(14, mcp_list), None);
    let mcp_prefixed = named("mcp_my_db_query", json!({}));
    check(&mut antigravity, ask(15, mcp_prefixed), chosen(15, "once"));
    let mcp_colon = named("mcp:my_db:drop", json!({}));
    check(&mut antigravity, ask(16, mcp_colon), chosen(16, "no"));
    // Missing server or tool falls back to `other` and is asked.
    let mcp_incomplete = named("call_mcp_tool", json!({"ServerName": "my_db"}));
    check(&mut antigravity, ask(17, mcp_incomplete), None);
}

/// The count of tokens covers the whole conversation. What a CLI counts for
/// each turn is added to what the conversation used before, and a CLI that
/// counts the whole conversation is taken at its word.
#[test]
fn the_count_of_tokens_covers_the_whole_conversation() {
    let before = Usage {
        input: 100,
        cached: 50,
        stored: 10,
        output: 20,
    };
    let conversation = Conversation {
        used: before,
        ..Conversation::default()
    };
    let session = |cli| Session::new(cli, Mode::Chat, &conversation, Path::new(FOLDER));
    let counted = |events: Vec<Event>| {
        let counts = events.into_iter().filter_map(|event| match event {
            Event::Usage(usage) => Some(usage),
            _ => None,
        });
        counts.collect::<Vec<Usage>>()
    };
    // Each turn read 10 tokens, 5 of them from a cache and 3 written to
    // one, and wrote 7.
    let once = |times: u64| Usage {
        input: 100 + 10 * times,
        cached: 50 + 5 * times,
        stored: 10 + 3 * times,
        output: 20 + 7 * times,
    };

    let mut claude = session(Cli::ClaudeCode);
    let counts = json!({
        "input_tokens": 2,
        "cache_creation_input_tokens": 3,
        "cache_read_input_tokens": 5,
        "output_tokens": 7,
    });
    let result = json!({"type": "result", "subtype": "success", "usage": counts});
    let mut events = read(&mut claude, result.clone()).0;
    events.extend(read(&mut claude, result).0);
    assert_eq!(counted(events), [once(1), once(2)]);

    // The protocol counts the reasoning apart.
    let mut antigravity = session(Cli::Antigravity);
    open_antigravity(&mut antigravity);
    let counts = json!({
        "inputTokens": 2,
        "cachedReadTokens": 5,
        "cachedWriteTokens": 3,
        "outputTokens": 4,
        "thoughtTokens": 3,
    });
    let turn = &messages(&antigravity.message("go"))[0];
    let ended = json!({"jsonrpc": "2.0", "id": turn["id"], "result": {"stopReason": "end_turn", "usage": counts}});
    assert_eq!(counted(read(&mut antigravity, ended).0), [once(1)]);

    let mut codex = session(Cli::Codex);
    codex.opening();
    let total = json!({
        "inputTokens": 500,
        "cachedInputTokens": 200,
        "cacheWriteInputTokens": 30,
        "outputTokens": 40,
    });
    let update = json!({"method": "thread/tokenUsage/updated", "params": {"tokenUsage": {"total": total, "last": total}}});
    let whole = Usage {
        input: 500,
        cached: 200,
        stored: 30,
        output: 40,
    };
    assert_eq!(counted(read(&mut codex, update).0), [whole]);
}

/// Every `Event::ToolCall` carries a unified `action` alongside the CLI's
/// native name and input, plus structured `diffs` for file edits.
#[test]
fn tool_calls_report_unified_actions_and_diffs_across_clis() {
    let mut claude = chat(Cli::ClaudeCode);
    let claude_msg = json!({
        "type": "assistant",
        "message": {
            "content": [
                {
                    "type": "tool_use",
                    "id": "e1",
                    "name": "Edit",
                    "input": {"file_path": "/work/a.rs", "old_string": "old", "new_string": "new"}
                },
                {
                    "type": "tool_use",
                    "id": "m1",
                    "name": "MultiEdit",
                    "input": {
                        "file_path": "/work/b.rs",
                        "edits": [
                            {"old_string": "a", "new_string": "b"},
                            {"old_string": "c", "new_string": "d"}
                        ]
                    }
                },
                {
                    "type": "tool_use",
                    "id": "w1",
                    "name": "Write",
                    "input": {"file_path": "/work/c.rs", "content": "hello"}
                },
                {
                    "type": "tool_use",
                    "id": "c1",
                    "name": "Bash",
                    "input": {"command": "cargo test"}
                }
            ]
        }
    });
    let (events, _) = read(&mut claude, claude_msg);
    assert_eq!(
        events,
        [
            Event::ToolCall {
                id: "e1".into(),
                action: Action::Write(vec!["/work/a.rs".into()]),
                name: "Edit".into(),
                input: json!({"file_path": "/work/a.rs", "old_string": "old", "new_string": "new"}),
                diffs: vec![Diff {
                    path: "/work/a.rs".into(),
                    old: Some("old".into()),
                    new: Some("new".into()),
                    patch: None,
                }],
            },
            Event::ToolCall {
                id: "m1".into(),
                action: Action::Write(vec!["/work/b.rs".into()]),
                name: "MultiEdit".into(),
                input: json!({
                    "file_path": "/work/b.rs",
                    "edits": [
                        {"old_string": "a", "new_string": "b"},
                        {"old_string": "c", "new_string": "d"}
                    ]
                }),
                diffs: vec![
                    Diff {
                        path: "/work/b.rs".into(),
                        old: Some("a".into()),
                        new: Some("b".into()),
                        patch: None,
                    },
                    Diff {
                        path: "/work/b.rs".into(),
                        old: Some("c".into()),
                        new: Some("d".into()),
                        patch: None,
                    },
                ],
            },
            Event::ToolCall {
                id: "w1".into(),
                action: Action::Write(vec!["/work/c.rs".into()]),
                name: "Write".into(),
                input: json!({"file_path": "/work/c.rs", "content": "hello"}),
                diffs: vec![Diff {
                    path: "/work/c.rs".into(),
                    old: None,
                    new: Some("hello".into()),
                    patch: None,
                }],
            },
            Event::ToolCall {
                id: "c1".into(),
                action: Action::Command("cargo test".into()),
                name: "Bash".into(),
                input: json!({"command": "cargo test"}),
                diffs: Vec::new(),
            },
        ]
    );

    let mut codex = chat(Cli::Codex);
    codex.opening();
    let patch = "@@ -1 +1 @@\n-old\n+new\n";
    let fc = json!({
        "method": "item/started",
        "params": {
            "item": {
                "id": "fc1",
                "type": "fileChange",
                "changes": [{"path": "/work/a.rs", "kind": {"type": "update"}, "diff": patch}]
            }
        }
    });
    let cmd = json!({
        "method": "item/started",
        "params": {
            "item": {"id": "cmd1", "type": "commandExecution", "command": "/bin/sh -lc 'cargo check'"}
        }
    });
    let mcp = json!({
        "method": "item/started",
        "params": {
            "item": {"id": "mcp1", "type": "mcpToolCall", "server": "docs", "tool": "search"}
        }
    });
    let search = json!({
        "method": "item/started",
        "params": {
            "item": {"id": "ws1", "type": "webSearch", "query": "rust"}
        }
    });
    let mut events = Vec::new();
    for msg in [fc, cmd, mcp, search] {
        events.extend(read(&mut codex, msg).0);
    }
    assert_eq!(
        events,
        [
            Event::ToolCall {
                id: "fc1".into(),
                action: Action::Write(vec!["/work/a.rs".into()]),
                name: "fileChange".into(),
                input: json!({
                    "id": "fc1",
                    "type": "fileChange",
                    "changes": [{"path": "/work/a.rs", "kind": {"type": "update"}, "diff": patch}]
                }),
                diffs: vec![Diff {
                    path: "/work/a.rs".into(),
                    old: None,
                    new: None,
                    patch: Some(patch.into()),
                }],
            },
            Event::ToolCall {
                id: "cmd1".into(),
                action: Action::Command("cargo check".into()),
                name: "commandExecution".into(),
                input: json!({"id": "cmd1", "type": "commandExecution", "command": "/bin/sh -lc 'cargo check'"}),
                diffs: Vec::new(),
            },
            Event::ToolCall {
                id: "mcp1".into(),
                action: Action::Mcp {
                    server: "docs".into(),
                    tool: "search".into(),
                },
                name: "mcpToolCall".into(),
                input: json!({"id": "mcp1", "type": "mcpToolCall", "server": "docs", "tool": "search"}),
                diffs: Vec::new(),
            },
            Event::ToolCall {
                id: "ws1".into(),
                action: Action::Search("rust".into()),
                name: "webSearch".into(),
                input: json!({"id": "ws1", "type": "webSearch", "query": "rust"}),
                diffs: Vec::new(),
            },
        ]
    );

    let mut antigravity = chat(Cli::Antigravity);
    open_antigravity(&mut antigravity);
    let update = |u: Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": u}});
    let acp_diff = update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "a1",
        "name": "edit_file",
        "rawInput": {"Path": "/work/x.rs"},
        "content": [{"type": "diff", "path": "/work/x.rs", "oldText": "before", "newText": "after"}]
    }));
    let raw_replace = update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "a2",
        "name": "replace_file_content",
        "rawInput": {
            "TargetFile": "/work/y.rs",
            "TargetContent": "one",
            "ReplacementContent": "two"
        }
    }));
    let raw_write = update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "a3",
        "name": "write_file",
        "rawInput": {"Path": "/work/z.rs", "Content": "fresh"}
    }));
    let mut events = Vec::new();
    for msg in [acp_diff, raw_replace, raw_write] {
        events.extend(read(&mut antigravity, msg).0);
    }
    assert_eq!(
        events,
        [
            Event::ToolCall {
                id: "a1".into(),
                action: Action::Write(vec!["/work/x.rs".into()]),
                name: "edit_file".into(),
                input: json!({"Path": "/work/x.rs"}),
                diffs: vec![Diff {
                    path: "/work/x.rs".into(),
                    old: Some("before".into()),
                    new: Some("after".into()),
                    patch: None,
                }],
            },
            Event::ToolCall {
                id: "a2".into(),
                action: Action::Write(vec!["/work/y.rs".into()]),
                name: "replace_file_content".into(),
                input: json!({
                    "TargetFile": "/work/y.rs",
                    "TargetContent": "one",
                    "ReplacementContent": "two"
                }),
                diffs: vec![Diff {
                    path: "/work/y.rs".into(),
                    old: Some("one".into()),
                    new: Some("two".into()),
                    patch: None,
                }],
            },
            Event::ToolCall {
                id: "a3".into(),
                action: Action::Write(vec!["/work/z.rs".into()]),
                name: "write_file".into(),
                input: json!({"Path": "/work/z.rs", "Content": "fresh"}),
                diffs: vec![Diff {
                    path: "/work/z.rs".into(),
                    old: None,
                    new: Some("fresh".into()),
                    patch: None,
                }],
            },
        ]
    );
}

/// `Conversation::stream` selects complete blocks, incremental deltas, or both
/// uniformly across all CLIs, and asks Claude Code for partial messages only
/// when deltas are requested.
#[test]
fn streaming_modes_deliver_blocks_deltas_or_both_across_clis() {
    let make = |cli, stream| {
        let conv = Conversation {
            stream,
            ..Conversation::default()
        };
        Session::new(cli, Mode::Chat, &conv, Path::new(FOLDER))
    };

    // Claude Code flag and stream_event handling.
    let claude_blocks = make(Cli::ClaudeCode, Stream::Blocks);
    assert!(
        !claude_blocks
            .arguments()
            .iter()
            .any(|a| a == "--include-partial-messages")
    );
    let claude_deltas = make(Cli::ClaudeCode, Stream::Deltas);
    assert!(
        claude_deltas
            .arguments()
            .iter()
            .any(|a| a == "--include-partial-messages")
    );
    let claude_both = make(Cli::ClaudeCode, Stream::Both);
    assert!(
        claude_both
            .arguments()
            .iter()
            .any(|a| a == "--include-partial-messages")
    );

    let claude_wire = [
        json!({"type": "stream_event", "event": {"type": "message_start"}}),
        json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": "hm"}}}),
        json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "thinking_delta", "thinking": ""}}}),
        json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "hi"}}}),
        json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"type": "text_delta", "text": "!"}}}),
        json!({"type": "assistant", "message": {"content": [{"type": "thinking", "thinking": "hm"}, {"type": "text", "text": "hi!"}]}}),
    ];
    let run_seq = |mut s: Session, msgs: &[Value]| -> Vec<Event> {
        let mut out = Vec::new();
        for m in msgs {
            out.extend(read(&mut s, m.clone()).0);
        }
        out
    };
    assert_eq!(
        run_seq(claude_blocks, &claude_wire),
        [Event::Thinking("hm".into()), Event::Text("hi!".into())]
    );
    assert_eq!(
        run_seq(claude_deltas, &claude_wire),
        [
            Event::ThinkingDelta("hm".into()),
            Event::TextDelta("hi".into()),
            Event::TextDelta("!".into()),
        ]
    );
    assert_eq!(
        run_seq(claude_both, &claude_wire),
        [
            Event::ThinkingDelta("hm".into()),
            Event::TextDelta("hi".into()),
            Event::TextDelta("!".into()),
            Event::Thinking("hm".into()),
            Event::Text("hi!".into()),
        ]
    );

    // Codex delta notifications and completed items.
    let codex_wire = [
        json!({"method": "item/reasoning/summaryPartAdded", "params": {}}),
        json!({"method": "item/reasoning/summaryTextDelta", "params": {"delta": "plan"}}),
        json!({"method": "item/reasoning/textDelta", "params": {"delta": "!"}}),
        json!({"method": "item/completed", "params": {"item": {"id": "r1", "type": "reasoning", "summary": ["plan!"]}}}),
        json!({"method": "item/agentMessage/delta", "params": {"delta": "ok"}}),
        json!({"method": "item/agentMessage/delta", "params": {"delta": ""}}),
        json!({"method": "item/completed", "params": {"item": {"id": "m1", "type": "agentMessage", "text": "ok"}}}),
    ];
    assert_eq!(
        run_seq(make(Cli::Codex, Stream::Blocks), &codex_wire),
        [Event::Thinking("plan!".into()), Event::Text("ok".into())]
    );
    assert_eq!(
        run_seq(make(Cli::Codex, Stream::Deltas), &codex_wire),
        [
            Event::ThinkingDelta("plan".into()),
            Event::ThinkingDelta("!".into()),
            Event::TextDelta("ok".into()),
        ]
    );
    assert_eq!(
        run_seq(make(Cli::Codex, Stream::Both), &codex_wire),
        [
            Event::ThinkingDelta("plan".into()),
            Event::ThinkingDelta("!".into()),
            Event::Thinking("plan!".into()),
            Event::TextDelta("ok".into()),
            Event::Text("ok".into()),
        ]
    );

    // Antigravity chunks emit deltas immediately and flush complete blocks on boundaries.
    let run_agy = |stream| {
        let mut s = make(Cli::Antigravity, stream);
        open_antigravity(&mut s);
        let turn = &messages(&s.message("go"))[0];
        let chunk = |kind: &str, text: &str| {
            json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {"sessionId": "s", "update": {"sessionUpdate": kind, "content": {"type": "text", "text": text}}}
            })
        };
        let msgs = [
            chunk("agent_thought_chunk", "a"),
            chunk("agent_thought_chunk", "b"),
            chunk("agent_message_chunk", "x"),
            chunk("agent_message_chunk", "y"),
            json!({"jsonrpc": "2.0", "id": turn["id"], "result": {"stopReason": "end_turn"}}),
        ];
        run_seq(s, &msgs)
    };
    assert_eq!(
        run_agy(Stream::Blocks),
        [
            Event::Thinking("ab".into()),
            Event::Text("xy".into()),
            Event::Ended(End::Done),
        ]
    );
    assert_eq!(
        run_agy(Stream::Deltas),
        [
            Event::ThinkingDelta("a".into()),
            Event::ThinkingDelta("b".into()),
            Event::TextDelta("x".into()),
            Event::TextDelta("y".into()),
            Event::Ended(End::Done),
        ]
    );
    assert_eq!(
        run_agy(Stream::Both),
        [
            Event::ThinkingDelta("a".into()),
            Event::ThinkingDelta("b".into()),
            Event::Thinking("ab".into()),
            Event::TextDelta("x".into()),
            Event::TextDelta("y".into()),
            Event::Text("xy".into()),
            Event::Ended(End::Done),
        ]
    );
}

/// Context window occupancy and plan progress updates are normalized into
/// `Event::Context` and `Event::Plan` across all three CLIs.
#[test]
fn context_window_and_plans_normalize_across_clis() {
    // Claude Code: TodoWrite -> Plan, result -> Context from last iteration + modelUsage.
    let mut claude = chat(Cli::ClaudeCode);
    let init =
        json!({"type": "system", "subtype": "init", "session_id": "s", "model": "claude-haiku"});
    let todo = json!({
        "type": "assistant",
        "message": {
            "model": "claude-haiku",
            "content": [{
                "type": "tool_use",
                "id": "t1",
                "name": "TodoWrite",
                "input": {
                    "todos": [
                        {"content": "Read code", "status": "completed"},
                        {"content": "Edit code", "status": "in_progress"},
                        {"content": "Run tests", "status": "pending"}
                    ]
                }
            }]
        }
    });
    let result = json!({
        "type": "result",
        "subtype": "success",
        "usage": {
            "input_tokens": 100,
            "cache_creation_input_tokens": 500,
            "cache_read_input_tokens": 2000,
            "output_tokens": 50,
            "iterations": [
                {"input_tokens": 2, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 900}
            ]
        },
        "modelUsage": {
            "claude-haiku": {"contextWindow": 200_000},
            "other-subagent": {"contextWindow": 100_000}
        }
    });
    let mut events = Vec::new();
    for m in [init, todo, result] {
        events.extend(read(&mut claude, m).0);
    }
    assert!(events.contains(&Event::Plan(Plan {
        explanation: None,
        steps: vec![
            Step {
                description: "Read code".into(),
                status: StepStatus::Done,
            },
            Step {
                description: "Edit code".into(),
                status: StepStatus::InProgress,
            },
            Step {
                description: "Run tests".into(),
                status: StepStatus::Pending,
            },
        ],
    })));
    assert!(events.contains(&Event::Context(Context {
        used: 1002,
        size: 200_000,
    })));

    // Codex: turn/plan/updated -> Plan, thread/tokenUsage/updated -> Context.
    let mut codex = chat(Cli::Codex);
    codex.opening();
    let plan_msg = json!({
        "method": "turn/plan/updated",
        "params": {
            "explanation": "Finishing up",
            "plan": [
                {"step": "Compile", "status": "completed"},
                {"step": "Verify", "status": "inProgress"}
            ]
        }
    });
    let usage_msg = json!({
        "method": "thread/tokenUsage/updated",
        "params": {
            "tokenUsage": {
                "modelContextWindow": 258_400,
                "last": {"inputTokens": 9_341},
                "total": {"inputTokens": 18_566, "cachedInputTokens": 9_088, "outputTokens": 110}
            }
        }
    });
    let mut events = read(&mut codex, plan_msg).0;
    events.extend(read(&mut codex, usage_msg).0);
    assert!(events.contains(&Event::Plan(Plan {
        explanation: Some("Finishing up".into()),
        steps: vec![
            Step {
                description: "Compile".into(),
                status: StepStatus::Done,
            },
            Step {
                description: "Verify".into(),
                status: StepStatus::InProgress,
            },
        ],
    })));
    assert!(events.contains(&Event::Context(Context {
        used: 9_341,
        size: 258_400,
    })));

    // Antigravity: ACP plan update, update_steps tool call, and usage_update.
    let mut agy = chat(Cli::Antigravity);
    open_antigravity(&mut agy);
    let update = |u: Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": u}});
    let acp_plan = update(json!({
        "sessionUpdate": "plan",
        "entries": [
            {"content": "Step A", "status": "completed"},
            {"content": "Step B", "status": "skipped"},
            {"content": "Step C", "status": "failed"}
        ]
    }));
    let steps_tool = update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "u1",
        "name": "update_steps",
        "rawInput": {
            "steps": [{"title": "Ship", "status": "in_progress"}]
        }
    }));
    let ctx_msg = update(json!({
        "sessionUpdate": "usage_update",
        "used": 12_345,
        "size": 1_048_576
    }));
    let mut events = Vec::new();
    for m in [acp_plan, steps_tool, ctx_msg] {
        events.extend(read(&mut agy, m).0);
    }
    assert!(events.contains(&Event::Plan(Plan {
        explanation: None,
        steps: vec![
            Step {
                description: "Step A".into(),
                status: StepStatus::Done,
            },
            Step {
                description: "Step B".into(),
                status: StepStatus::Skipped,
            },
            Step {
                description: "Step C".into(),
                status: StepStatus::Failed,
            },
        ],
    })));
    assert!(events.contains(&Event::Plan(Plan {
        explanation: None,
        steps: vec![Step {
            description: "Ship".into(),
            status: StepStatus::InProgress,
        }],
    })));
    assert!(events.contains(&Event::Context(Context {
        used: 12_345,
        size: 1_048_576,
    })));
}

/// Agent questions normalize into `Event::Question` across all three CLIs,
/// accept replies or declines exactly once, and auto-decline in one-shot mode.
#[test]
fn questions_normalize_reply_decline_and_auto_decline_in_one_shot() {
    // Claude Code: AskUserQuestion.
    let mut claude = chat(Cli::ClaudeCode);
    let ask = |id: &str| {
        json!({
            "type": "control_request",
            "request_id": id,
            "request": {
                "subtype": "can_use_tool",
                "tool_name": "AskUserQuestion",
                "input": {
                    "questions": [{
                        "question": "Which target?",
                        "header": "Target",
                        "multiSelect": true,
                        "options": [
                            {"label": "Linux", "description": "ELF"},
                            {"label": "macOS", "description": "Mach-O"}
                        ]
                    }]
                }
            }
        })
    };
    let (events, replies) = read(&mut claude, ask("q1"));
    assert!(replies.is_empty());
    assert_eq!(
        events,
        [Event::Question {
            id: "q1".into(),
            questions: vec![Question {
                id: "Which target?".into(),
                header: Some("Target".into()),
                prompt: "Which target?".into(),
                options: vec![
                    QuestionOption {
                        label: "Linux".into(),
                        description: Some("ELF".into()),
                    },
                    QuestionOption {
                        label: "macOS".into(),
                        description: Some("Mach-O".into()),
                    },
                ],
                multi_select: true,
                secret: false,
            }],
        }]
    );
    let answers = BTreeMap::from([("Which target?".into(), vec!["Linux".into(), "macOS".into()])]);
    let reply = messages(&claude.reply("q1", Some(&answers)));
    assert_eq!(reply[0]["response"]["response"]["behavior"], json!("allow"));
    assert_eq!(
        reply[0]["response"]["response"]["updatedInput"]["answers"]["Which target?"],
        json!("Linux, macOS")
    );
    // Second reply to the same id is ignored.
    assert!(claude.reply("q1", Some(&answers)).is_empty());

    // Declining sends deny; one-shot auto-declines without emitting Event::Question.
    read(&mut claude, ask("q2"));
    let declined = messages(&claude.reply("q2", None));
    assert_eq!(
        declined[0]["response"]["response"]["behavior"],
        json!("deny")
    );
    let mut claude_oneshot = Session::new(
        Cli::ClaudeCode,
        Mode::OneShot,
        &Conversation::default(),
        Path::new(FOLDER),
    );
    let (events, replies) = read(&mut claude_oneshot, ask("q3"));
    assert!(events.is_empty());
    assert_eq!(
        replies[0]["response"]["response"]["behavior"],
        json!("deny")
    );

    // Codex: item/tool/requestUserInput.
    let mut codex = chat(Cli::Codex);
    codex.opening();
    let codex_ask = |id: u64| {
        json!({
            "id": id,
            "method": "item/tool/requestUserInput",
            "params": {
                "threadId": "t",
                "turnId": "u",
                "itemId": "i",
                "isBlocking": true,
                "questions": [{
                    "id": "token",
                    "header": "Auth",
                    "question": "Enter token",
                    "isSecret": true,
                    "options": [{"label": "Skip", "description": "Continue without"}]
                }]
            }
        })
    };
    let (events, replies) = read(&mut codex, codex_ask(10));
    assert!(replies.is_empty());
    assert_eq!(
        events,
        [Event::Question {
            id: "10".into(),
            questions: vec![Question {
                id: "token".into(),
                header: Some("Auth".into()),
                prompt: "Enter token".into(),
                options: vec![QuestionOption {
                    label: "Skip".into(),
                    description: Some("Continue without".into()),
                }],
                multi_select: false,
                secret: true,
            }],
        }]
    );
    let answers = BTreeMap::from([("token".into(), vec!["Skip".into()])]);
    assert_eq!(
        messages(&codex.reply("10", Some(&answers))),
        [json!({"id": 10, "result": {"answers": {"token": {"answers": ["Skip"]}}}})]
    );
    assert!(codex.reply("10", Some(&answers)).is_empty());

    let mut codex_oneshot = Session::new(
        Cli::Codex,
        Mode::OneShot,
        &Conversation::default(),
        Path::new(FOLDER),
    );
    let (events, replies) = read(&mut codex_oneshot, codex_ask(11));
    assert!(events.is_empty());
    assert_eq!(replies, [json!({"id": 11, "result": {"answers": {}}})]);

    // Antigravity: session/ask_question and elicitation/create.
    let mut agy = chat(Cli::Antigravity);
    open_antigravity(&mut agy);
    let agy_ask = json!({
        "jsonrpc": "2.0",
        "id": 20,
        "method": "session/ask_question",
        "params": {
            "questions": [{
                "question": "Proceed?",
                "options": ["Yes", "No"],
                "is_multi_select": false
            }]
        }
    });
    let (events, replies) = read(&mut agy, agy_ask);
    assert!(replies.is_empty());
    assert_eq!(
        events,
        [Event::Question {
            id: "20".into(),
            questions: vec![Question {
                id: "Proceed?".into(),
                header: None,
                prompt: "Proceed?".into(),
                options: vec![
                    QuestionOption {
                        label: "Yes".into(),
                        description: None,
                    },
                    QuestionOption {
                        label: "No".into(),
                        description: None,
                    },
                ],
                multi_select: false,
                secret: false,
            }],
        }]
    );
    let answers = BTreeMap::from([("Proceed?".into(), vec!["Yes".into()])]);
    assert_eq!(
        messages(&agy.reply("20", Some(&answers))),
        [json!({"jsonrpc": "2.0", "id": 20, "result": {"answers": {"Proceed?": ["Yes"]}}})]
    );

    let elicit = json!({
        "jsonrpc": "2.0",
        "id": 21,
        "method": "elicitation/create",
        "params": {"message": "Provide API host"}
    });
    let (events, _) = read(&mut agy, elicit);
    assert_eq!(
        events,
        [Event::Question {
            id: "21".into(),
            questions: vec![Question {
                id: "response".into(),
                header: None,
                prompt: "Provide API host".into(),
                options: Vec::new(),
                multi_select: false,
                secret: false,
            }],
        }]
    );
    assert_eq!(
        messages(&agy.reply("21", None)),
        [json!({"jsonrpc": "2.0", "id": 21, "result": {"action": "decline"}})]
    );
}

/// MCP servers, conversation forking, structured output schemas, and
/// Antigravity's screen `--effort` option map onto each CLI's native mechanism.
#[test]
fn mcp_servers_fork_output_schema_and_antigravity_screen_effort() {
    let mut mcp_servers = BTreeMap::new();
    mcp_servers.insert(
        "local".into(),
        McpServer::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "srv".into()],
            env: BTreeMap::from([("K".into(), "V".into())]),
        },
    );
    mcp_servers.insert(
        "remote".into(),
        McpServer::Http {
            url: "https://example.com/mcp".into(),
            headers: BTreeMap::from([("X-Auth".into(), "tok".into())]),
        },
    );
    let schema = json!({"type": "object", "properties": {"ok": {"type": "boolean"}}});
    let conv = Conversation {
        resume: Some("orig".into()),
        fork: true,
        instructions: Some("Be brief.".into()),
        model: Some("m".into()),
        effort: Some("high".into()),
        mcp_servers,
        output_schema: Some(schema.clone()),
        ..Conversation::default()
    };

    // Claude Code: --fork-session, --mcp-config + --strict-mcp-config, --json-schema.
    let mut claude = Session::new(Cli::ClaudeCode, Mode::OneShot, &conv, Path::new(FOLDER));
    let args = claude.arguments();
    assert!(args.iter().any(|a| a == "--fork-session"));
    assert!(args.iter().any(|a| a == "--strict-mcp-config"));
    assert!(args.iter().any(|a| a == &format!("--json-schema={schema}")));
    let mcp_flag = args
        .iter()
        .find_map(|a| a.strip_prefix("--mcp-config="))
        .expect("--mcp-config");
    let mcp_json: Value = serde_json::from_str(mcp_flag).unwrap();
    assert_eq!(
        mcp_json,
        json!({
            "mcpServers": {
                "local": {"command": "npx", "args": ["-y", "srv"], "env": {"K": "V"}},
                "remote": {"type": "http", "url": "https://example.com/mcp", "headers": {"X-Auth": "tok"}}
            }
        })
    );
    // StructuredOutput tool is auto-allowed and result.structured_output becomes Event::Text.
    let ask_structured = json!({
        "type": "control_request",
        "request_id": "so1",
        "request": {"subtype": "can_use_tool", "tool_name": "StructuredOutput", "input": {"ok": true}}
    });
    let (events, replies) = read(&mut claude, ask_structured);
    assert!(events.is_empty());
    assert_eq!(
        replies[0]["response"]["response"]["behavior"],
        json!("allow")
    );
    let result = json!({"type": "result", "subtype": "success", "structured_output": {"ok": true}, "usage": {}});
    let (events, _) = read(&mut claude, result);
    assert_eq!(events[0], Event::Text(r#"{"ok":true}"#.into()));

    // Codex: thread/fork, config.mcp_servers, outputSchema on turn/start, and screen `fork`.
    let mut codex = Session::new(Cli::Codex, Mode::Chat, &conv, Path::new(FOLDER));
    let open_msg = &messages(&codex.opening())[2];
    assert_eq!(open_msg["method"], "thread/fork");
    assert_eq!(open_msg["params"]["threadId"], "orig");
    assert_eq!(
        open_msg["params"]["config"]["mcp_servers"],
        json!({
            "local": {"command": "npx", "args": ["-y", "srv"], "env": {"K": "V"}, "default_tools_approval_mode": "prompt"},
            "remote": {"url": "https://example.com/mcp", "http_headers": {"X-Auth": "tok"}, "default_tools_approval_mode": "prompt"}
        })
    );
    let _ = codex.message("go");
    let (_, replies) = read(
        &mut codex,
        json!({"id": 1, "result": {"thread": {"id": "forked"}}}),
    );
    assert_eq!(replies[0]["method"], "turn/start");
    assert_eq!(replies[0]["params"]["outputSchema"], schema);
    let codex_screen = Cli::Codex.screen(&conv).unwrap();
    assert_eq!(codex_screen[0], "fork");
    assert_eq!(codex_screen.last().map(String::as_str), Some("orig"));
    let bad_codex_resume = Conversation {
        resume: Some("--all".into()),
        ..Conversation::default()
    };
    assert!(Cli::Codex.screen(&bad_codex_resume).is_err());
    assert!(codex_screen.iter().any(|arg| {
        arg == concat!(
            r#"--config=mcp_servers={"local"={command="npx",args=["-y","srv"],env={"K"="V"}},"#,
            r#""remote"={url="https://example.com/mcp",http_headers={"X-Auth"="tok"}}}"#
        )
    }));

    // Antigravity: session/fork, ACP mcpServers array, schema in systemPrompt.append,
    // and screen supports --effort while still rejecting instructions.
    let mut agy = Session::new(Cli::Antigravity, Mode::Chat, &conv, Path::new(FOLDER));
    let open_msg = &messages(&agy.opening())[1];
    assert_eq!(open_msg["method"], "session/fork");
    assert_eq!(open_msg["params"]["sessionId"], "orig");
    assert_eq!(
        open_msg["params"]["mcpServers"],
        json!([
            {"name": "local", "command": "npx", "args": ["-y", "srv"], "env": [{"name": "K", "value": "V"}]},
            {"type": "http", "name": "remote", "url": "https://example.com/mcp", "headers": [{"name": "X-Auth", "value": "tok"}]}
        ])
    );
    let append = open_msg["params"]["_meta"]["antigravity"]["systemPrompt"]["append"]
        .as_str()
        .unwrap();
    assert!(append.contains("Be brief."));
    assert!(append.contains(&schema.to_string()));
    // A fork answer missing sessionId must fail rather than reusing `orig`.
    let (events, _) = read(&mut agy, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
    assert_eq!(
        events,
        [Event::Ended(End::Failed(
            "The program opened no session.".into()
        ))]
    );

    let agy_screen_ok = Conversation {
        model: Some("gemini-3.8-flash".into()),
        effort: Some("high".into()),
        resume: Some("s1".into()),
        ..Conversation::default()
    };
    assert_eq!(
        Cli::Antigravity.screen(&agy_screen_ok).unwrap(),
        [
            "--model=gemini-3.8-flash",
            "--effort=high",
            "--conversation=s1"
        ]
    );
    assert!(Cli::Antigravity.screen(&conv).is_err());
    // Forking a resumed session or attaching MCP servers fails loudly on Antigravity's screen.
    let agy_screen_fork = Conversation {
        resume: Some("s1".into()),
        fork: true,
        ..Conversation::default()
    };
    assert!(matches!(
        Cli::Antigravity.screen(&agy_screen_fork),
        Err(agent::Error::UnsupportedScreen {
            cli: Cli::Antigravity,
            ..
        })
    ));
    // `fork: true` without `resume` has no effect and is accepted.
    let agy_screen_new_fork = Conversation {
        fork: true,
        ..Conversation::default()
    };
    assert!(
        Cli::Antigravity
            .screen(&agy_screen_new_fork)
            .unwrap()
            .is_empty()
    );
    let agy_screen_mcp = Conversation {
        mcp_servers: conv.mcp_servers.clone(),
        ..Conversation::default()
    };
    assert!(matches!(
        Cli::Antigravity.screen(&agy_screen_mcp),
        Err(agent::Error::UnsupportedScreen {
            cli: Cli::Antigravity,
            ..
        })
    ));
}

/// Answering a request that the CLI already cancelled never writes a reply
/// and never records `AllowAlways` for future identical actions.
#[test]
fn cancelled_requests_do_not_grant_allow_always() {
    // Claude Code: control_cancel_request
    let mut claude = chat(Cli::ClaudeCode);
    let ask = |id: &str| {
        json!({
            "type": "control_request",
            "request_id": id,
            "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "rm -r build"}}
        })
    };
    let (events, _) = read(&mut claude, ask("c1"));
    assert_eq!(asks(&events), ["c1"]);
    let (events, _) = read(
        &mut claude,
        json!({"type": "control_cancel_request", "request_id": "c1"}),
    );
    assert_eq!(
        events,
        [Event::Cancelled {
            request: "c1".into()
        }]
    );
    assert!(claude.answer("c1", Decision::AllowAlways).is_empty());
    // A subsequent identical request must still ask the caller.
    let (events, replies) = read(&mut claude, ask("c2"));
    assert_eq!(asks(&events), ["c2"]);
    assert!(replies.is_empty());

    // Codex: serverRequest/resolved
    let mut codex = chat(Cli::Codex);
    let ask_codex = |id: u64| {
        json!({
            "id": id,
            "method": "item/commandExecution/requestApproval",
            "params": {"command": "/bin/sh -lc 'rm -r build'"}
        })
    };
    let (events, _) = read(&mut codex, ask_codex(10));
    assert_eq!(asks(&events), ["10"]);
    let (events, _) = read(
        &mut codex,
        json!({"method": "serverRequest/resolved", "params": {"requestId": 10}}),
    );
    assert_eq!(
        events,
        [Event::Cancelled {
            request: "10".into()
        }]
    );
    assert!(codex.answer("10", Decision::AllowAlways).is_empty());
    let (events, replies) = read(&mut codex, ask_codex(11));
    assert_eq!(asks(&events), ["11"]);
    assert!(replies.is_empty());
    // Answering a request first means Codex's `serverRequest/resolved` ack
    // does not emit a spurious `Event::Cancelled`.
    assert!(!codex.answer("11", Decision::Deny).is_empty());
    let (events, _) = read(
        &mut codex,
        json!({"method": "serverRequest/resolved", "params": {"requestId": 11}}),
    );
    assert!(events.is_empty());

    // Turn end dismisses every still-pending permission and question across
    // all three CLIs in arrival order before `Event::Ended`.
    let mut claude_end = chat(Cli::ClaudeCode);
    let _ = claude_end.message("go");
    let _ = read(&mut claude_end, ask("p1"));
    let _ = read(
        &mut claude_end,
        json!({
            "type": "control_request",
            "request_id": "q1",
            "request": {"subtype": "can_use_tool", "tool_name": "AskUserQuestion", "input": {"questions": [{"id": "a", "question": "Pick?"}]}}
        }),
    );
    let _ = claude_end.interrupt();
    let (events, _) = read(
        &mut claude_end,
        json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "usage": {}}),
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Cancelled { .. } | Event::Ended(_)))
            .cloned()
            .collect::<Vec<_>>(),
        [
            Event::Cancelled {
                request: "p1".into()
            },
            Event::Cancelled {
                request: "q1".into()
            },
            Event::Ended(End::Interrupted),
        ]
    );

    let mut agy_end = chat(Cli::Antigravity);
    let _ = open_antigravity(&mut agy_end);
    let _ = agy_end.message("go");
    let _ = read(
        &mut agy_end,
        ask_antigravity(json!(5), &["allow_once", "reject_once"]),
    );
    let (events, _) = read(
        &mut agy_end,
        json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "cancelled"}}),
    );
    assert_eq!(
        events,
        [
            Event::Cancelled {
                request: "5".into()
            },
            Event::Ended(End::Interrupted),
        ]
    );

    // MissingHome formats human-readable CLI names.
    assert!(
        agent::Error::MissingHome {
            cli: Cli::ClaudeCode
        }
        .to_string()
        .starts_with("Claude Code needs a home folder")
    );
    assert!(
        agent::Error::MissingHome {
            cli: Cli::Antigravity
        }
        .to_string()
        .starts_with("Antigravity needs a home folder")
    );
}

/// Missing resumed sessions and expired/missing auth normalize into
/// `End::SessionNotFound` and `End::AuthRequired` across all three CLIs,
/// preserving the raw error message for logs while keeping generic failures as
/// `End::Failed`.
#[test]
fn failure_kinds_normalize_session_not_found_and_auth_required_across_clis() {
    let resumed = Conversation {
        resume: Some("00000000-0000-4000-8000-000000000000".into()),
        ..Conversation::default()
    };

    // Claude Code: missing session (`startup_failure_reason` + `errors[0]`).
    let mut claude = Session::new(Cli::ClaudeCode, Mode::OneShot, &resumed, Path::new(FOLDER));
    let (events, _) = read(
        &mut claude,
        json!({
            "type": "result",
            "subtype": "error_during_execution",
            "is_error": true,
            "startup_failure_reason": "resume_target_not_found",
            "errors": ["No conversation found with session ID: 00000000-0000-4000-8000-000000000000"],
            "usage": {}
        }),
    );
    assert!(matches!(
        events.last(),
        Some(Event::Ended(End::SessionNotFound(msg))) if msg.contains("No conversation found")
    ));

    // Claude Code: auth required (`api_error: "no_credential"` + assistant auth error).
    let mut claude_auth = chat(Cli::ClaudeCode);
    let _ = read(
        &mut claude_auth,
        json!({
            "type": "assistant",
            "error": "authentication_failed",
            "api_error": "no_credential",
            "message": {"content": [{"type": "text", "text": "Not logged in · Please run /login"}]}
        }),
    );
    let (events, _) = read(
        &mut claude_auth,
        json!({
            "type": "result",
            "subtype": "success",
            "is_error": true,
            "api_error": "no_credential",
            "result": "Not logged in · Please run /login",
            "usage": {}
        }),
    );
    assert!(matches!(
        events.last(),
        Some(Event::Ended(End::AuthRequired(msg))) if msg.contains("Not logged in")
    ));

    // Codex: missing rollout on `thread/resume`.
    let mut codex = Session::new(Cli::Codex, Mode::Chat, &resumed, Path::new(FOLDER));
    let _ = codex.opening();
    let (events, _) = read(
        &mut codex,
        json!({"id": 1, "error": {"code": -32600, "message": "no rollout found for thread id 00000000-0000-4000-8000-000000000000"}}),
    );
    assert!(matches!(
        events.as_slice(),
        [Event::Ended(End::SessionNotFound(msg))] if msg.contains("no rollout found")
    ));

    // Codex: unauthorized turn error (`codexErrorInfo: "unauthorized"`).
    let mut codex_auth = chat(Cli::Codex);
    let _ = codex_auth.opening();
    let _ = read(
        &mut codex_auth,
        json!({"id": 1, "result": {"thread": {"id": "t1"}}}),
    );
    let (events, _) = read(
        &mut codex_auth,
        json!({
            "method": "turn/completed",
            "params": {"turn": {"id": "u1", "status": "failed", "error": {"message": "401 Unauthorized", "codexErrorInfo": "unauthorized"}}}
        }),
    );
    assert!(matches!(
        events.as_slice(),
        [Event::Ended(End::AuthRequired(msg))] if msg == "401 Unauthorized"
    ));

    // Antigravity: missing session on `session/resume`.
    let mut agy = Session::new(Cli::Antigravity, Mode::Chat, &resumed, Path::new(FOLDER));
    let _ = agy.opening();
    let (events, _) = read(
        &mut agy,
        json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32603, "message": "Failed to read session 00000000-0000-4000-8000-000000000000; retry, or load it with session/load"}}),
    );
    assert!(matches!(
        events.as_slice(),
        [Event::Ended(End::SessionNotFound(msg))] if msg.contains("Failed to read session")
    ));

    // Antigravity: auth required on `session/new` (`code: -32000`).
    let mut agy_auth = chat(Cli::Antigravity);
    let _ = agy_auth.opening();
    let (events, _) = read(
        &mut agy_auth,
        json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "Authentication required"}}),
    );
    assert!(matches!(
        events.as_slice(),
        [Event::Ended(End::AuthRequired(msg))] if msg == "Authentication required"
    ));

    // Generic failures stay `End::Failed`.
    let mut claude_other = chat(Cli::ClaudeCode);
    let (events, _) = read(
        &mut claude_other,
        json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "result": "model overloaded", "usage": {}}),
    );
    assert_eq!(
        events.last(),
        Some(&Event::Ended(End::Failed("model overloaded".into())))
    );
}

/// Multimodal messages with text and inline images encode into each CLI's
/// native content blocks.
#[test]
fn multimodal_messages_encode_text_and_images_across_clis() {
    let msg = Message {
        content: vec![
            Content::Text("Describe this.".into()),
            Content::image_bytes(b"PNG", "image/png"),
        ],
    };

    let mut claude = chat(Cli::ClaudeCode);
    let sent = messages(&claude.send(&msg));
    assert_eq!(
        sent[0]["message"]["content"],
        json!([
            {"type": "text", "text": "Describe this."},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "UE5H"}}
        ])
    );

    let mut codex = chat(Cli::Codex);
    codex.opening();
    assert!(codex.send(&msg).is_empty());
    let (_, replies) = read(
        &mut codex,
        json!({"id": 1, "result": {"thread": {"id": "t"}}}),
    );
    assert_eq!(
        replies[0]["params"]["input"],
        json!([
            {"type": "text", "text": "Describe this.", "text_elements": []},
            {"type": "image", "url": "data:image/png;base64,UE5H"}
        ])
    );

    let mut agy = chat(Cli::Antigravity);
    open_antigravity(&mut agy);
    let sent = messages(&agy.send(&msg));
    assert_eq!(
        sent[0]["params"]["prompt"],
        json!([
            {"type": "text", "text": "Describe this."},
            {"type": "image", "data": "UE5H", "mimeType": "image/png"}
        ])
    );
}

/// Switching model and effort mid-chat emits each CLI's native control
/// request or next-turn override, and is a no-op in one-shot mode.
#[test]
fn mid_chat_model_and_effort_switching_works_across_clis() {
    // Claude Code: control_request `set_model` and `apply_flag_settings`.
    let mut claude = chat(Cli::ClaudeCode);
    let m = messages(&claude.set_model("opus"));
    assert_eq!(m[0]["type"], "control_request");
    assert_eq!(
        m[0]["request"],
        json!({"subtype": "set_model", "model": "opus"})
    );
    let e = messages(&claude.set_effort("high"));
    assert_eq!(
        e[0]["request"],
        json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": "high"}})
    );
    let mut one_shot = Session::new(
        Cli::ClaudeCode,
        Mode::OneShot,
        &Conversation::default(),
        Path::new(FOLDER),
    );
    assert!(one_shot.set_model("opus").is_empty());
    assert!(one_shot.set_effort("high").is_empty());

    // Codex: applies overrides to subsequent `turn/start` requests.
    let mut codex = chat(Cli::Codex);
    codex.opening();
    read(
        &mut codex,
        json!({"id": 1, "result": {"thread": {"id": "t"}}}),
    );
    assert!(codex.set_model("gpt-6.2-sol").is_empty());
    assert!(codex.set_effort("xhigh").is_empty());
    let turn = messages(&codex.message("go"));
    assert_eq!(turn[0]["method"], "turn/start");
    assert_eq!(turn[0]["params"]["model"], "gpt-6.2-sol");
    assert_eq!(turn[0]["params"]["effort"], "xhigh");

    // Antigravity: sends `session/set_config_option` and holds prompts until settled.
    let mut agy = chat(Cli::Antigravity);
    open_antigravity(&mut agy);
    let change_m = messages(&agy.set_model("gemini-4-neon-high"));
    let change_e = messages(&agy.set_effort("high"));
    assert_eq!(change_m[0]["method"], "session/set_config_option");
    assert_eq!(change_m[0]["params"]["configId"], "model");
    assert_eq!(change_m[0]["params"]["value"], "gemini-4-neon-high");
    assert_eq!(change_e[0]["params"]["configId"], "thought_level");
    assert_eq!(change_e[0]["params"]["value"], "high");
    // Queued message waits until both changes settle.
    assert!(agy.message("after switch").is_empty());
    let (_, r1) = read(
        &mut agy,
        json!({"jsonrpc": "2.0", "id": change_m[0]["id"], "result": {}}),
    );
    assert!(r1.is_empty());
    let (_, r2) = read(
        &mut agy,
        json!({"jsonrpc": "2.0", "id": change_e[0]["id"], "result": {}}),
    );
    assert_eq!(r2[0]["method"], "session/prompt");

    // A rejected mid-chat config change while a turn with a pending permission
    // is active surfaces as `Event::Other` without cancelling the pending
    // permission or ending the live turn.
    let (perm_events, _) = read(
        &mut agy,
        json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "session/request_permission",
            "params": {
                "toolCall": {"name": "run_command", "rawInput": {"CommandLine": "rm -r build"}},
                "options": [
                    {"optionId": "allow", "kind": "allow_once"},
                    {"optionId": "deny", "kind": "reject_once"}
                ]
            }
        }),
    );
    assert!(matches!(perm_events[0], Event::Permission { ref id, .. } if id == "99"));
    let bad_change = messages(&agy.set_model("nonexistent-model"));
    let (err_events, _) = read(
        &mut agy,
        json!({
            "jsonrpc": "2.0",
            "id": bad_change[0]["id"],
            "error": {"code": -32602, "message": "unknown model"}
        }),
    );
    assert_eq!(err_events.len(), 1);
    assert!(matches!(err_events[0], Event::Other(_)));
    let answered = messages(&agy.answer("99", Decision::Deny));
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0]["result"]["outcome"]["optionId"], "deny");

    // Concurrent Codex MCP calls to distinct tools on the same server fail
    // closed instead of arbitrarily attributing the approval to an allowed tool.
    let mcp_conv = Conversation {
        permissions: Permissions::Restricted {
            rules: vec![
                Rule {
                    covers: Covers::Mcp {
                        server: Some("db".into()),
                        tool: Some("read_rows".into()),
                    },
                    decision: Ruling::Allow,
                },
                Rule {
                    covers: Covers::Mcp {
                        server: Some("db".into()),
                        tool: Some("drop_table".into()),
                    },
                    decision: Ruling::Deny,
                },
            ],
            search: false,
            subagents: false,
        },
        ..Conversation::default()
    };
    let mut codex_mcp = Session::new(Cli::Codex, Mode::Chat, &mcp_conv, Path::new(FOLDER));
    let _ = codex_mcp.opening();
    read(
        &mut codex_mcp,
        json!({"id": 1, "result": {"thread": {"id": "t-mcp"}}}),
    );
    read(
        &mut codex_mcp,
        json!({"method": "item/started", "params": {"item": {"id": "m1", "type": "mcpToolCall", "server": "db", "tool": "read_rows"}}}),
    );
    read(
        &mut codex_mcp,
        json!({"method": "item/started", "params": {"item": {"id": "m2", "type": "mcpToolCall", "server": "db", "tool": "drop_table"}}}),
    );
    let (ev, rep) = read(
        &mut codex_mcp,
        json!({
            "id": 7,
            "method": "mcpServer/elicitation/request",
            "params": {"serverName": "db", "_meta": {"codex_approval_kind": "mcp_tool_call"}}
        }),
    );
    assert!(
        rep.is_empty(),
        "ambiguous concurrent MCP call must not auto-allow"
    );
    assert!(matches!(
        &ev[0],
        Event::Permission {
            action: Action::Mcp { server, tool },
            ..
        } if server == "db" && tool.is_empty()
    ));
}
