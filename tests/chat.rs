//! What a chat owes its program whatever the program writes: one answer to
//! each request that waits for one, and no turn for a thread that is not
//! open. The messages are written by hand here, since the real CLIs do not
//! send them on demand.

use agent::{Cli, Conversation, Decision, End, Event, Mode, Permissions, Session};
use serde_json::{Value, json};

fn chat(cli: Cli) -> Session {
    let conversation = Conversation {
        resume: None,
        instructions: None,
        model: None,
        effort: None,
        permissions: Permissions::Ask,
    };
    Session::new(cli, Mode::Chat, &conversation)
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
    assert_eq!(events, [Event::Ended(End::Interrupted)]);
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
    assert!(session.message("second").is_empty());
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
                name: "run_command".to_owned(),
                input: json!({}),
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
    let conversation = Conversation {
        resume: None,
        instructions: None,
        model: None,
        effort: None,
        permissions: Permissions::Ask,
    };
    let mut session = Session::new(Cli::Antigravity, Mode::OneShot, &conversation);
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

/// A program that starts when its input ends is given its prompt, and its
/// input is closed at once.
#[test]
fn a_one_shot_run_of_a_prompt_ends_its_input_with_the_prompt() {
    for cli in [Cli::ClaudeCode, Cli::Codex] {
        let conversation = Conversation {
            resume: None,
            instructions: None,
            model: None,
            effort: None,
            permissions: Permissions::Ask,
        };
        let mut session = Session::new(cli, Mode::OneShot, &conversation);
        assert!(session.opening().is_empty());
        assert!(!session.done_writing());
        assert_eq!(session.message("prompt"), b"prompt");
        assert!(session.done_writing());
    }
}

/// Allowing a request from now on takes what each CLI offers for that, and
/// is a plain allow where it offers nothing of the kind.
#[test]
fn allowing_from_now_on_takes_what_each_cli_offers_for_it() {
    // Claude Code suggests rules, and where to keep each. They are taken
    // for this run, and none for a file of settings.
    let mut session = chat(Cli::ClaudeCode);
    let ask = |id: &str, suggestions: Value| {
        let request = json!({
            "subtype": "can_use_tool",
            "tool_name": "Bash",
            "input": {"command": "echo hi"},
            "permission_suggestions": suggestions,
        });
        json!({"type": "control_request", "request_id": id, "request": request})
    };
    let rule = |kept: &str| json!({"type": "addRules", "behavior": "allow", "destination": kept});
    let suggestions = json!([rule("localSettings"), rule("userSettings")]);
    for (id, suggestions, kept) in [
        (
            "a",
            suggestions,
            Some(json!([rule("session"), rule("session")])),
        ),
        ("b", Value::Null, None),
    ] {
        read(&mut session, ask(id, suggestions));
        let answer = messages(&session.answer(id, Decision::AllowAlways));
        let mut expected = json!({"behavior": "allow", "updatedInput": {"command": "echo hi"}});
        if let Some(kept) = kept {
            expected["updatedPermissions"] = kept;
        }
        assert_eq!(answer[0]["response"]["response"], expected, "{id}");
    }

    // Codex offers decisions with each request. The one for the session is
    // taken. The one with a rule for the commands of this kind never is:
    // Codex writes that rule to its settings, where it outlasts the run.
    let mut session = chat(Cli::Codex);
    session.opening();
    let rule = json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["ls"]}});
    for (id, offered, taken) in [
        (1, json!(["accept", rule, "cancel"]), json!("accept")),
        (
            2,
            json!(["accept", rule, "acceptForSession"]),
            json!("acceptForSession"),
        ),
        (3, json!(["accept", "decline"]), json!("accept")),
        (4, Value::Null, json!("accept")),
    ] {
        let method = "item/commandExecution/requestApproval";
        let params = json!({"availableDecisions": offered});
        read(
            &mut session,
            json!({"id": id, "method": method, "params": params}),
        );
        let answer = messages(&session.answer(&id.to_string(), Decision::AllowAlways));
        assert_eq!(answer, [json!({"id": id, "result": {"decision": taken}})]);
    }

    // Antigravity offers options, each of a kind.
    let mut session = chat(Cli::Antigravity);
    open_antigravity(&mut session);
    for (id, kinds, taken) in [
        (
            7,
            &["allow_once", "allow_always", "reject_once"][..],
            "the-allow_always",
        ),
        (8, &["allow_once", "reject_once"][..], "the-allow_once"),
    ] {
        read(&mut session, ask_antigravity(json!(id), kinds));
        let answer = messages(&session.answer(&id.to_string(), Decision::AllowAlways));
        let outcome = json!({"outcome": "selected", "optionId": taken});
        assert_eq!(answer[0]["result"]["outcome"], outcome, "{id}");
    }
}

/// The level between asking and everything is, for each CLI and each way
/// to use it, the setting that the CLI has for it.
#[test]
fn the_level_between_asking_and_everything_is_the_one_of_each_cli() {
    let edits = Conversation {
        permissions: Permissions::Edits,
        ..Conversation::default()
    };
    let arguments = |cli, mode| Session::new(cli, mode, &edits).arguments().to_vec();
    let has = |arguments: &[String], argument: &str| arguments.iter().any(|one| one == argument);

    let one_shot = arguments(Cli::ClaudeCode, Mode::OneShot);
    assert!(has(&one_shot, "--permission-mode=acceptEdits"));
    assert!(!has(&one_shot, "--permission-prompt-tool=stdio"));
    let chatting = arguments(Cli::ClaudeCode, Mode::Chat);
    assert!(has(&chatting, "--permission-mode=acceptEdits"));
    assert!(has(&chatting, "--permission-prompt-tool=stdio"));

    let one_shot = arguments(Cli::Codex, Mode::OneShot);
    assert!(has(&one_shot, "--config=sandbox_mode=\"workspace-write\""));
    let opening = messages(&Session::new(Cli::Codex, Mode::Chat, &edits).opening());
    let thread = opening
        .iter()
        .find(|message| message["method"] == "thread/start");
    let params = &thread.expect("the thread is opened")["params"];
    assert_eq!(
        (&params["approvalPolicy"], &params["sandbox"]),
        (&json!("on-request"), &json!("workspace-write"))
    );

    let mut session = Session::new(Cli::Antigravity, Mode::Chat, &edits);
    let opening = messages(&session.opening());
    let opened = json!({"jsonrpc": "2.0", "id": opening[1]["id"], "result": {"sessionId": "s"}});
    let (_, settings) = read(&mut session, opened);
    assert_eq!(
        settings[0]["params"],
        json!({"sessionId": "s", "configId": "mode", "value": "accept-edits"})
    );
}

/// Opens the session of an agent that is known by the protocol alone, and
/// has the program take each of its settings. Returns the settings, as the
/// option and its value, and what the session wrote once it was ready.
fn open_acp(session: &mut Session) -> (Vec<(Value, Value)>, Vec<Value>) {
    let opening = messages(&session.opening());
    assert_eq!(opening[1]["method"], "session/new");
    assert_eq!(opening[1]["params"], json!({"mcpServers": []}));
    let opened = json!({"jsonrpc": "2.0", "id": opening[1]["id"], "result": {"sessionId": "s"}});
    let (_, settings) = read(session, opened);
    let mut released = Vec::new();
    for setting in &settings {
        let taken = json!({"jsonrpc": "2.0", "id": setting["id"], "result": {}});
        released.extend(read(session, taken).1);
    }
    let option = |setting: &Value| {
        let params = &setting["params"];
        (params["configId"].clone(), params["value"].clone())
    };
    (settings.iter().map(option).collect(), released)
}

/// An agent that is known by the protocol alone gets what the protocol has
/// a word for: a model and an effort, as the options that it names. It gets
/// no argument and nothing of another agent's own. The instructions, which
/// the protocol has no place for, are the start of the first message of a
/// new conversation, and of that one only.
#[test]
fn an_agent_known_by_its_protocol_gets_what_the_protocol_names() {
    let conversation = Conversation {
        instructions: Some("Be brief.".into()),
        model: Some("small".into()),
        effort: Some("high".into()),
        ..Conversation::default()
    };
    let mut session = Session::new(Cli::Acp, Mode::Chat, &conversation);
    assert!(session.arguments().is_empty());
    assert!(session.message("hello").is_empty());
    let (settings, released) = open_acp(&mut session);
    assert_eq!(
        settings,
        [
            (json!("model"), json!("small")),
            (json!("thought_level"), json!("high"))
        ]
    );
    let said = |message: &Value| message["params"]["prompt"][0]["text"].clone();
    assert_eq!(said(&released[0]), "Be brief.\n\nhello");
    assert_eq!(said(&messages(&session.message("again"))[0]), "again");

    // A conversation that is resumed has had its instructions.
    let resumed = Conversation {
        resume: Some("s".into()),
        ..conversation
    };
    let mut session = Session::new(Cli::Acp, Mode::Chat, &resumed);
    let opening = messages(&session.opening());
    let opened = json!({"jsonrpc": "2.0", "id": opening[1]["id"], "result": {}});
    let (_, settings) = read(&mut session, opened);
    for setting in &settings {
        read(
            &mut session,
            json!({"jsonrpc": "2.0", "id": setting["id"], "result": {}}),
        );
    }
    assert_eq!(said(&messages(&session.message("hello"))[0]), "hello");
}

/// Such an agent has no setting that the library knows for what it may do
/// without asking, so the session does it: it allows by itself what the
/// level of the conversation covers, by the kind of what the agent wants to
/// do, and asks the caller for the rest.
#[test]
fn what_an_agent_known_by_its_protocol_may_do_is_allowed_as_it_asks() {
    let ask = |id: u64, kind: &str| {
        let options = json!([
            {"optionId": "always", "kind": "allow_always"},
            {"optionId": "once", "kind": "allow_once"},
            {"optionId": "no", "kind": "reject_once"},
        ]);
        let call = json!({"toolCallId": "call", "kind": kind, "title": "something"});
        let params = json!({"sessionId": "s", "toolCall": call, "options": options});
        json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": params})
    };
    let in_the_folder = ["read", "search", "edit", "delete", "move"];
    let beyond = ["execute", "fetch", "think", "other", ""];
    for (level, allowed) in [
        (Permissions::Ask, &[][..]),
        (Permissions::Edits, &in_the_folder[..]),
        (
            Permissions::Everything,
            &[in_the_folder, beyond].concat()[..],
        ),
    ] {
        let conversation = Conversation {
            permissions: level,
            ..Conversation::default()
        };
        let mut session = Session::new(Cli::Acp, Mode::Chat, &conversation);
        // No setting stands for the level.
        assert_eq!(open_acp(&mut session).0, []);
        for (id, kind) in in_the_folder.iter().chain(&beyond).enumerate() {
            let (events, replies) = read(&mut session, ask(id as u64, kind));
            if allowed.contains(kind) {
                // For this once, and the caller is not asked.
                let once = json!({"outcome": "selected", "optionId": "once"});
                assert_eq!(replies[0]["result"]["outcome"], once, "{level:?} {kind}");
                assert_eq!(events, [], "{level:?} {kind}");
            } else {
                assert_eq!(asks(&events), [id.to_string()], "{level:?} {kind}");
                assert_eq!(replies, [json!(null); 0], "{level:?} {kind}");
            }
        }
    }
}
