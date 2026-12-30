//! Unified session management tests: listing, reading transcripts, inspecting
//! on-disk file footprints, forking, deleting, and path-traversal rejection
//! across Claude Code, Codex, and Antigravity.

use std::path::PathBuf;
use std::{env, fs};

use agent::{
    Action, Cli, Content, Context, Diff, Event, Message, SessionFiles, SessionInfo,
    parse_antigravity_list, parse_antigravity_load, parse_codex_list, parse_codex_transcript,
    session_files, validate_session_id,
};
#[cfg(feature = "run")]
use agent::{Plan, Run, Step, StepStatus};
use serde_json::json;

fn temp_home(tag: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("agent-sessions-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Session IDs that could escape the CLI's storage directory are rejected
/// before any filesystem or CLI operation runs.
#[test]
fn invalid_session_ids_are_rejected() {
    let home = temp_home("invalid");
    for bad in [
        "",
        ".",
        "..",
        "-",
        "-a",
        "--all",
        "a/b",
        "a\\b",
        "../escape",
        "x..y",
        "a\0b",
    ] {
        assert!(validate_session_id(bad).is_err(), "{bad:?}");
        for cli in [Cli::ClaudeCode, Cli::Codex, Cli::Antigravity] {
            assert!(session_files(cli, &home, bad).is_err(), "{cli:?} {bad:?}");
        }
    }
    let _ = fs::remove_dir_all(&home);
}

/// Claude Code sessions support full disk-backed list, read, files, fork, and
/// delete without touching unrelated sessions.
#[cfg(feature = "run")]
#[test]
fn claude_session_lifecycle_list_read_files_fork_and_delete() {
    let home = temp_home("claude");
    let proj = home.join(".claude/projects/-work-demo");
    fs::create_dir_all(&proj).unwrap();

    let id = "11111111-1111-4111-8111-111111111111";
    let jsonl = [
        json!({
            "type": "user",
            "sessionId": id,
            "cwd": "/work/demo",
            "timestamp": "2026-12-01T10:00:00Z",
            "message": {
                "role": "user",
                "content": [
                    {"type": "text", "text": "Fix a.rs"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "UE5H"}}
                ]
            }
        }),
        json!({
            "type": "assistant",
            "sessionId": id,
            "timestamp": "2026-12-01T10:00:05Z",
            "message": {
                "role": "assistant",
                "content": [
                    {"type": "thinking", "thinking": "Checking a.rs"},
                    {"type": "tool_use", "id": "t1", "name": "Edit", "input": {"file_path": "/work/demo/a.rs", "old_string": "old", "new_string": "new"}},
                    {"type": "tool_use", "id": "t2", "name": "TodoWrite", "input": {"todos": [{"content": "Fix bug", "status": "completed"}]}}
                ]
            }
        }),
        json!({
            "type": "user",
            "sessionId": id,
            "timestamp": "2026-12-01T10:00:06Z",
            "message": {
                "role": "user",
                "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "ok", "is_error": false}]
            }
        }),
        json!({
            "type": "assistant",
            "sessionId": id,
            "timestamp": "2026-12-01T10:00:10Z",
            "message": {
                "role": "assistant",
                "content": [{"type": "text", "text": "Done."}]
            }
        }),
        json!({"type": "summary", "sessionId": id, "summary": "Fix a.rs bug"}),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");
    fs::write(proj.join(format!("{id}.jsonl")), format!("{jsonl}\n")).unwrap();
    fs::create_dir_all(proj.join(id)).unwrap();
    fs::write(proj.join(id).join("sub.txt"), "subagent").unwrap();
    let fh = home.join(format!(".claude/file-history/{id}"));
    fs::create_dir_all(&fh).unwrap();
    fs::write(fh.join("snap"), "12345").unwrap();

    let mut run = Run::new(Cli::ClaudeCode);
    run.home = Some(home.clone());

    // List
    let listed = run.sessions().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, id);
    assert_eq!(listed[0].title.as_deref(), Some("Fix a.rs bug"));
    assert_eq!(listed[0].cwd, Some(PathBuf::from("/work/demo")));
    assert_eq!(listed[0].created_at, Some(1_796_119_200));
    assert_eq!(listed[0].updated_at, Some(1_796_119_210));
    assert!(listed[0].size_bytes.unwrap() > jsonl.len() as u64);

    // Files
    let files = run.session_files(id).unwrap();
    assert_eq!(files.paths.len(), 3);
    assert_eq!(Some(files.size_bytes), listed[0].size_bytes);

    // Read
    let transcript = run.session_read(id).unwrap();
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(
        transcript.turns[0].user,
        Some(Message {
            content: vec![
                Content::Text("Fix a.rs".into()),
                Content::Image {
                    data: "UE5H".into(),
                    media_type: "image/png".into(),
                },
            ],
        })
    );
    assert_eq!(
        transcript.turns[0].events,
        [
            Event::Thinking("Checking a.rs".into()),
            Event::ToolCall {
                id: "t1".into(),
                action: Action::Write(vec!["/work/demo/a.rs".into()]),
                name: "Edit".into(),
                input: json!({"file_path": "/work/demo/a.rs", "old_string": "old", "new_string": "new"}),
                diffs: vec![Diff {
                    path: "/work/demo/a.rs".into(),
                    old: Some("old".into()),
                    new: Some("new".into()),
                    patch: None,
                }],
            },
            Event::ToolCall {
                id: "t2".into(),
                action: Action::Other("TodoWrite".into()),
                name: "TodoWrite".into(),
                input: json!({"todos": [{"content": "Fix bug", "status": "completed"}]}),
                diffs: Vec::new(),
            },
            Event::Plan(Plan {
                explanation: None,
                steps: vec![Step {
                    description: "Fix bug".into(),
                    status: StepStatus::Done,
                }],
            }),
            Event::ToolResult {
                id: "t1".into(),
                output: "ok".into(),
                failed: false,
            },
            Event::Text("Done.".into()),
        ]
    );

    // Fork
    let forked_id = run.session_fork(id).unwrap();
    assert_ne!(forked_id, id);
    assert_eq!(forked_id.len(), 36);
    assert_eq!(&forked_id[14..15], "4");
    let forked_raw = fs::read_to_string(proj.join(format!("{forked_id}.jsonl"))).unwrap();
    assert!(!forked_raw.contains(id));
    assert!(forked_raw.contains(&forked_id));
    assert!(proj.join(&forked_id).join("sub.txt").exists());
    let forked = run.session_read(&forked_id).unwrap();
    assert_eq!(forked.turns, transcript.turns);

    // Delete original; forked session remains untouched.
    let deleted = run.session_delete(id).unwrap();
    assert_eq!(deleted, files);
    assert!(run.session_files(id).unwrap().paths.is_empty());
    let remaining = run.sessions().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, forked_id);

    let _ = fs::remove_dir_all(&home);
}

/// Codex `thread/list`, `thread/read`, and on-disk rollout footprints normalize
/// into the same `SessionInfo`, `Transcript`, and `SessionFiles` types.
#[test]
fn codex_session_parsing_and_footprint() {
    let home = temp_home("codex");
    let id = "01999999-aaaa-7bbb-8ccc-dddddddddddd";
    let rollout = home.join(format!(
        ".codex/sessions/2026/12/07/rollout-2026-{id}.jsonl"
    ));
    fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    fs::write(&rollout, "{}\n").unwrap();

    let files = session_files(Cli::Codex, &home, id).unwrap();
    assert_eq!(
        files,
        SessionFiles {
            id: id.into(),
            paths: vec![rollout.clone()],
            size_bytes: 3,
        }
    );
    // Partial substrings like the year or prefix must not match unrelated rollouts.
    for unrelated in ["2026", "rollout", "aaaa", "ddddddddddd"] {
        assert!(
            session_files(Cli::Codex, &home, unrelated)
                .unwrap()
                .paths
                .is_empty(),
            "unexpected match for {unrelated:?}"
        );
    }

    let list_resp = json!({
        "id": 1,
        "result": {
            "data": [{
                "id": id,
                "name": "Refactor parser",
                "preview": "ignored preview",
                "cwd": "/work/repo",
                "createdAt": 1_796_000_000u64,
                "updatedAt": 1_796_000_100u64,
                "path": rollout.to_string_lossy()
            }]
        }
    });
    let listed = parse_codex_list(&list_resp).unwrap();
    assert_eq!(
        listed,
        [SessionInfo {
            id: id.into(),
            title: Some("Refactor parser".into()),
            cwd: Some("/work/repo".into()),
            created_at: Some(1_796_000_000),
            updated_at: Some(1_796_000_100),
            size_bytes: Some(3),
        }]
    );

    let read_resp = json!({
        "id": 1,
        "result": {
            "thread": {
                "id": id,
                "preview": "Run tests",
                "cwd": "/work/repo",
                "createdAt": 1_796_000_000u64,
                "updatedAt": 1_796_000_100u64,
                "turns": [{
                    "id": "turn-1",
                    "items": [
                        {
                            "id": "u1",
                            "type": "userMessage",
                            "content": [
                                {"type": "text", "text": "Run tests"},
                                {"type": "image", "url": "data:image/png;base64,UE5H"}
                            ]
                        },
                        {"id": "r1", "type": "reasoning", "summary": ["Running cargo test"]},
                        {
                            "id": "c1",
                            "type": "commandExecution",
                            "command": "/bin/sh -lc 'cargo test'",
                            "aggregatedOutput": "ok",
                            "status": "completed",
                            "exitCode": 0
                        },
                        {"id": "a1", "type": "agentMessage", "text": "All green."}
                    ]
                }]
            }
        }
    });
    let transcript = parse_codex_transcript(&read_resp).unwrap();
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(
        transcript.turns[0].user,
        Some(Message {
            content: vec![
                Content::Text("Run tests".into()),
                Content::Image {
                    data: "UE5H".into(),
                    media_type: "image/png".into(),
                },
            ],
        })
    );
    assert_eq!(transcript.turns[0].events.len(), 4);
    assert_eq!(
        transcript.turns[0].events[0],
        Event::Thinking("Running cargo test".into())
    );
    assert!(matches!(
        &transcript.turns[0].events[1],
        Event::ToolCall { action: Action::Command(cmd), .. } if cmd == "cargo test"
    ));
    assert_eq!(
        transcript.turns[0].events[2],
        Event::ToolResult {
            id: "c1".into(),
            output: "ok".into(),
            failed: false,
        }
    );
    assert_eq!(
        transcript.turns[0].events[3],
        Event::Text("All green.".into())
    );

    let _ = fs::remove_dir_all(&home);
}

/// Antigravity `session/list`, `session/load` notification replay, and on-disk
/// DB/brain footprints normalize into the same shared types.
#[test]
fn antigravity_session_parsing_and_footprint() {
    let home = temp_home("antigravity");
    let id = "22222222-2222-4222-8222-222222222222";
    let conv_dir = home.join(".gemini/antigravity-cli/conversations");
    let brain_dir = home.join(format!(".gemini/antigravity-cli/brain/{id}"));
    fs::create_dir_all(&conv_dir).unwrap();
    fs::create_dir_all(&brain_dir).unwrap();
    fs::write(conv_dir.join(format!("{id}.db")), "sqlite").unwrap();
    fs::write(brain_dir.join("note.md"), "artifact").unwrap();

    let files = session_files(Cli::Antigravity, &home, id).unwrap();
    assert_eq!(files.paths.len(), 2);
    assert_eq!(files.size_bytes, 6 + 8);

    let list_resp = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "sessions": [{
                "sessionId": id,
                "cwd": "/work/app",
                "title": "Add tests",
                "updatedAt": "2026-12-07T04:24:40Z"
            }]
        }
    });
    let listed = parse_antigravity_list(&list_resp).unwrap();
    assert_eq!(
        listed,
        [SessionInfo {
            id: id.into(),
            title: Some("Add tests".into()),
            cwd: Some("/work/app".into()),
            created_at: None,
            updated_at: Some(1_796_617_480),
            size_bytes: None,
        }]
    );

    let update = |u: serde_json::Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": id, "update": u}});
    let replay = vec![
        update(
            json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "Edit x.rs"}}),
        ),
        update(
            json!({"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": "Plan"}}),
        ),
        update(json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "tc1",
            "name": "edit_file",
            "rawInput": {"Path": "/work/app/x.rs"},
            "content": [{"type": "diff", "path": "/work/app/x.rs", "oldText": "a", "newText": "b"}]
        })),
        update(json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "tc1",
            "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "edited"}}]
        })),
        update(
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Updated"}}),
        ),
        update(
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": " x.rs."}}),
        ),
        update(json!({"sessionUpdate": "usage_update", "used": 100, "size": 1000})),
    ];
    let transcript = parse_antigravity_load(id, &replay, None);
    assert_eq!(transcript.info.title.as_deref(), Some("Edit x.rs"));
    assert_eq!(transcript.turns.len(), 1);
    assert_eq!(transcript.turns[0].user, Some(Message::text("Edit x.rs")));

    // Interleaved text -> image -> text user chunks preserve exact order.
    let interleaved = vec![
        update(
            json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "Before "}}),
        ),
        update(
            json!({"sessionUpdate": "user_message_chunk", "content": {"type": "image", "data": "UE5H", "mimeType": "image/png"}}),
        ),
        update(
            json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "after"}}),
        ),
    ];
    let mixed = parse_antigravity_load(id, &interleaved, None);
    assert_eq!(
        mixed.turns[0].user,
        Some(Message {
            content: vec![
                Content::Text("Before ".into()),
                Content::Image {
                    data: "UE5H".into(),
                    media_type: "image/png".into(),
                },
                Content::Text("after".into()),
            ],
        })
    );

    // Claude transcripts derive a title from the first text block even when an
    // image block precedes it.
    let img_first = json!({
        "type": "user",
        "sessionId": id,
        "message": {
            "role": "user",
            "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "UE5H"}},
                {"type": "text", "text": "Describe this image"}
            ]
        }
    });
    let claude_img = agent::parse_claude_transcript(id, &format!("{img_first}\n"), None);
    assert_eq!(
        claude_img.info.title.as_deref(),
        Some("Describe this image")
    );
    assert_eq!(
        transcript.turns[0].events,
        [
            Event::Thinking("Plan".into()),
            Event::ToolCall {
                id: "tc1".into(),
                action: Action::Write(vec!["/work/app/x.rs".into()]),
                name: "edit_file".into(),
                input: json!({"Path": "/work/app/x.rs"}),
                diffs: vec![Diff {
                    path: "/work/app/x.rs".into(),
                    old: Some("a".into()),
                    new: Some("b".into()),
                    patch: None,
                }],
            },
            Event::ToolResult {
                id: "tc1".into(),
                output: "edited".into(),
                failed: false,
            },
            Event::Text("Updated x.rs.".into()),
            Event::Context(Context {
                used: 100,
                size: 1000,
            }),
        ]
    );

    let _ = fs::remove_dir_all(&home);
}

/// Session helpers never follow symlinks during footprint inspection, listing,
/// forking, or deletion, preventing symlink cycles and outside-home traversal.
#[cfg(unix)]
#[test]
fn session_operations_ignore_symlinks() {
    use std::os::unix::fs::symlink;

    let home = temp_home("symlinks");
    let outside = temp_home("symlinks-outside");
    let secret = outside.join("secret.txt");
    fs::write(&secret, "top-secret").unwrap();

    // Codex symlink loop inside .codex/sessions must not loop or match.
    let codex_dir = home.join(".codex/sessions/2026/12/07");
    fs::create_dir_all(&codex_dir).unwrap();
    let id = "33333333-3333-4333-8333-333333333333";
    symlink(&codex_dir, codex_dir.join("loop")).unwrap();
    symlink(&secret, codex_dir.join(format!("rollout-2026-{id}.jsonl"))).unwrap();
    assert!(
        session_files(Cli::Codex, &home, id)
            .unwrap()
            .paths
            .is_empty()
    );

    // Claude symlinked project, session, or subdir entries are never followed,
    // copied on fork, or deleted outside `home`.
    #[cfg(feature = "run")]
    {
        let proj = home.join(".claude/projects/-work-demo");
        fs::create_dir_all(&proj).unwrap();
        let line = json!({
            "type": "user",
            "sessionId": id,
            "cwd": "/work/demo",
            "timestamp": "2026-12-01T10:00:00Z",
            "message": {"role": "user", "content": "Hello"}
        });
        fs::write(proj.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
        fs::create_dir_all(proj.join(id)).unwrap();
        symlink(&secret, proj.join(id).join("link.txt")).unwrap();
        symlink(&outside, proj.join(id).join("outside-dir")).unwrap();
        fs::create_dir_all(home.join(".claude/file-history")).unwrap();
        symlink(&outside, home.join(format!(".claude/file-history/{id}"))).unwrap();

        let mut run = Run::new(Cli::ClaudeCode);
        run.home = Some(home.clone());
        let forked = run.session_fork(id).unwrap();
        assert!(!proj.join(&forked).join("link.txt").exists());
        assert!(!proj.join(&forked).join("outside-dir").exists());
        run.session_delete(id).unwrap();
        assert!(secret.exists(), "outside file must never be deleted");
    }

    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(&outside);
}

/// Codex `Run::sessions` follows `nextCursor` across pages until exhausted.
#[cfg(all(unix, feature = "run"))]
#[test]
fn codex_sessions_paginates_across_cursors() {
    use std::os::unix::fs::PermissionsExt;

    let home = temp_home("codex-pages");
    let script = home.join("fake-codex");
    fs::write(
        &script,
        r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    if msg.get("method") == "initialize":
        print(json.dumps({"id": msg["id"], "result": {}}), flush=True)
    elif msg.get("method") == "thread/list":
        cursor = msg.get("params", {}).get("cursor")
        if cursor is None:
            res = {"data": [{"id": "t1", "name": "First"}], "nextCursor": "p2"}
        elif cursor == "p2":
            res = {"data": [{"id": "t2", "name": "Second"}], "nextCursor": None}
        else:
            res = {"data": [], "nextCursor": None}
        print(json.dumps({"id": msg["id"], "result": res}), flush=True)
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let mut run = Run::new(Cli::Codex);
    run.program = Some(script);
    run.home = Some(home.clone());
    let listed = run.sessions().unwrap();
    let ids: Vec<&str> = listed.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["t1", "t2"]);

    let _ = fs::remove_dir_all(&home);
}
