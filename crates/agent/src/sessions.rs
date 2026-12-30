//! Unified session management across Claude Code, Codex, and Antigravity:
//! listing saved sessions, reading conversation history into unified turns,
//! inspecting exact on-disk file footprints, forking, and deleting sessions.

use std::collections::HashSet;
use std::fs;
#[cfg(feature = "run")]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use serde_json::Value;
#[cfg(feature = "run")]
use serde_json::json;

use crate::account::seconds;
use crate::json::text;
use crate::{
    Action, Cli, Content, Context, Error, Event, Message, Plan, Step, antigravity, claude, codex,
    step_status,
};

/// Summary metadata of a saved conversation session.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SessionInfo {
    /// Conversation identifier used for resuming, forking, or deleting.
    pub id: String,
    /// Session title or summary derived from the CLI or first prompt.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub title: Option<String>,
    /// Working directory where the session ran, when recorded.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub cwd: Option<PathBuf>,
    /// Creation time as Unix seconds, when reported by the CLI.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub created_at: Option<u64>,
    /// Last update time as Unix seconds, when reported by the CLI.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub updated_at: Option<u64>,
    /// Total bytes on disk across this session's files, when known.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub size_bytes: Option<u64>,
}

/// Full transcript of a saved session: metadata plus normalized turns.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Transcript {
    /// Summary metadata for the saved session.
    pub info: SessionInfo,
    /// Chronological user/agent turns recorded in the session.
    pub turns: Vec<Turn>,
}

/// One user-prompt / agent-response turn in a saved [`Transcript`].
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Turn {
    /// User message that started this turn, if recorded.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub user: Option<Message>,
    /// Normalized agent events emitted during this turn.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub events: Vec<Event>,
}

/// On-disk files and directories belonging to a saved session inside a home
/// folder.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SessionFiles {
    /// Identifier of the session whose files were inspected.
    pub id: String,
    /// Existing files and directories owned by this session under the home
    /// folder.
    pub paths: Vec<PathBuf>,
    /// Total byte size across all listed paths.
    pub size_bytes: u64,
}

/// Validates that a session id cannot traverse paths outside its CLI directory
/// or be interpreted as a command-line flag.
pub fn validate_session_id(id: &str) -> Result<(), Error> {
    if id.is_empty()
        || id == "."
        || id == ".."
        || id.starts_with('-')
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || id.contains('\0')
    {
        return Err(Error::ErrandFailed(format!("invalid session id: {id:?}")));
    }
    Ok(())
}

/// Inspects the exact on-disk files and directories belonging to `id` inside
/// `home` for `cli`, and computes their total byte size.
pub fn session_files(cli: Cli, home: &Path, id: &str) -> Result<SessionFiles, Error> {
    validate_session_id(id)?;
    let mut paths = Vec::new();
    match cli {
        Cli::ClaudeCode => {
            let projects = home.join(".claude/projects");
            if let Ok(entries) = fs::read_dir(&projects) {
                for project in entries.flatten() {
                    let dir = project.path();
                    if !is_real_dir(&dir) {
                        continue;
                    }
                    let jsonl = dir.join(format!("{id}.jsonl"));
                    if is_real_file(&jsonl) {
                        paths.push(jsonl);
                    }
                    let sub = dir.join(id);
                    if is_real_entry(&sub) {
                        paths.push(sub);
                    }
                }
            }
            for rel in [
                format!(".claude/file-history/{id}"),
                format!(".claude/session-env/{id}"),
                format!(".claude/sessions/{id}.json"),
            ] {
                let candidate = home.join(rel);
                if is_real_entry(&candidate) {
                    paths.push(candidate);
                }
            }
        }
        Cli::Codex => {
            for root in [
                home.join(".codex/sessions"),
                home.join(".codex/archived_sessions"),
            ] {
                collect_matching_files(&root, id, &mut paths);
            }
        }
        Cli::Antigravity => {
            let conv = home.join(".gemini/antigravity-cli/conversations");
            for suffix in ["db", "db-wal", "db-shm", "pb"] {
                let candidate = conv.join(format!("{id}.{suffix}"));
                if is_real_file(&candidate) {
                    paths.push(candidate);
                }
            }
            let brain = home.join(".gemini/antigravity-cli/brain").join(id);
            if is_real_entry(&brain) {
                paths.push(brain);
            }
            let annotations = home.join(".gemini/antigravity-cli/annotations");
            if let Ok(entries) = fs::read_dir(&annotations) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !is_real_entry(&path) {
                        continue;
                    }
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if name == id || name.starts_with(&format!("{id}.")) {
                        paths.push(path);
                    }
                }
            }
        }
    }
    paths.sort();
    paths.dedup();
    let size_bytes = paths.iter().map(|p| path_size(p)).sum();
    Ok(SessionFiles {
        id: id.to_owned(),
        paths,
        size_bytes,
    })
}

/// Lists Claude Code sessions directly from `<home>/.claude/projects/*/*.jsonl`,
/// streaming each file line-by-line to extract metadata without materializing
/// full transcripts.
#[cfg(feature = "run")]
pub(crate) fn claude_list(home: &Path) -> Result<Vec<SessionInfo>, Error> {
    let projects = home.join(".claude/projects");
    let Ok(project_dirs) = fs::read_dir(&projects) else {
        return Ok(Vec::new());
    };
    let mut list = Vec::new();
    for project in project_dirs.flatten() {
        let dir = project.path();
        if !is_real_dir(&dir) {
            continue;
        }
        let Ok(files) = fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") || !is_real_file(&path) {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if validate_session_id(stem).is_err() {
                continue;
            }
            let size = Some(claude_session_size(home, &dir, &path, stem));
            if let Ok(info) = read_claude_session_info(stem, &path, size) {
                list.push(info);
            }
        }
    }
    list.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(list)
}

/// Computes the byte size of one Claude Code session whose `.jsonl` file lives
/// in `project_dir`, without re-scanning all sibling project directories.
#[cfg(feature = "run")]
fn claude_session_size(home: &Path, project_dir: &Path, jsonl: &Path, id: &str) -> u64 {
    let mut size = path_size(jsonl);
    let sub = project_dir.join(id);
    if is_real_entry(&sub) {
        size += path_size(&sub);
    }
    for rel in [
        format!(".claude/file-history/{id}"),
        format!(".claude/session-env/{id}"),
        format!(".claude/sessions/{id}.json"),
    ] {
        let candidate = home.join(rel);
        if is_real_entry(&candidate) {
            size += path_size(&candidate);
        }
    }
    size
}

/// Streams a Claude Code `.jsonl` file to extract only [`SessionInfo`]
/// metadata without retaining turns, events, diffs, or image payloads.
#[cfg(feature = "run")]
fn read_claude_session_info(
    id: &str,
    path: &Path,
    size_bytes: Option<u64>,
) -> std::io::Result<SessionInfo> {
    let mut reader = BufReader::new(fs::File::open(path)?);
    let mut line = Vec::new();
    let mut cwd: Option<PathBuf> = None;
    let mut title: Option<String> = None;
    let mut created_at: Option<u64> = None;
    let mut updated_at: Option<u64> = None;

    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if cwd.is_none()
            && let Some(dir) = record["cwd"].as_str().filter(|s| !s.is_empty())
        {
            cwd = Some(PathBuf::from(dir));
        }
        if let Some(ts) = record["timestamp"].as_str().and_then(seconds) {
            created_at = Some(created_at.map_or(ts, |prev| prev.min(ts)));
            updated_at = Some(updated_at.map_or(ts, |prev| prev.max(ts)));
        }
        match text(&record, "type") {
            "summary" => {
                if let Some(s) = record["summary"].as_str().filter(|s| !s.is_empty()) {
                    title = Some(s.to_owned());
                }
            }
            "user" if title.is_none() && !record["isMeta"].as_bool().unwrap_or(false) => {
                title = first_user_title(&record["message"]["content"]);
            }
            _ => {}
        }
    }

    Ok(SessionInfo {
        id: id.to_owned(),
        title,
        cwd,
        created_at,
        updated_at,
        size_bytes,
    })
}

#[cfg(feature = "run")]
fn first_user_title(content: &Value) -> Option<String> {
    match content {
        Value::String(s) if !s.is_empty() => snippet(s),
        Value::Array(blocks) => blocks.iter().find_map(|block| {
            (text(block, "type") == "text")
                .then(|| text(block, "text"))
                .filter(|t| !t.is_empty())
                .and_then(snippet)
        }),
        _ => None,
    }
}

/// Reads a saved Claude Code session transcript from disk.
#[cfg(feature = "run")]
pub(crate) fn claude_read(home: &Path, id: &str) -> Result<Transcript, Error> {
    validate_session_id(id)?;
    let path = find_claude_jsonl(home, id)
        .ok_or_else(|| Error::ErrandFailed(format!("session not found: {id}")))?;
    let contents = fs::read_to_string(&path)?;
    let size = session_files(Cli::ClaudeCode, home, id)
        .ok()
        .map(|f| f.size_bytes);
    Ok(parse_claude_transcript(id, &contents, size))
}

/// Forks a saved Claude Code session on disk into a freshly generated UUID,
/// rewriting `sessionId` in every JSONL record and copying any sibling
/// `<id>/` directory.
#[cfg(feature = "run")]
pub(crate) fn claude_fork(home: &Path, id: &str) -> Result<String, Error> {
    validate_session_id(id)?;
    let source = find_claude_jsonl(home, id)
        .ok_or_else(|| Error::ErrandFailed(format!("session not found: {id}")))?;
    let parent = source
        .parent()
        .ok_or_else(|| Error::ErrandFailed("session file has no parent directory".into()))?;
    let new_id = new_uuid_v4();
    let contents = fs::read_to_string(&source)?;
    let mut rewritten = String::with_capacity(contents.len());
    for line in contents.lines() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(mut record) => {
                if record.get("sessionId").is_some() {
                    record["sessionId"] = json!(new_id);
                }
                rewritten.push_str(&record.to_string());
                rewritten.push('\n');
            }
            Err(_) => {
                rewritten.push_str(line);
                rewritten.push('\n');
            }
        }
    }
    fs::write(parent.join(format!("{new_id}.jsonl")), rewritten)?;
    let sub = parent.join(id);
    if is_real_dir(&sub) {
        copy_dir_all(&sub, &parent.join(&new_id))?;
    }
    Ok(new_id)
}

/// Deletes a saved Claude Code session and all its owned files under `home`.
#[cfg(feature = "run")]
pub(crate) fn claude_delete(home: &Path, id: &str) -> Result<SessionFiles, Error> {
    let files = session_files(Cli::ClaudeCode, home, id)?;
    if files.paths.is_empty() {
        return Err(Error::ErrandFailed(format!("session not found: {id}")));
    }
    for path in &files.paths {
        let Ok(meta) = fs::symlink_metadata(path) else {
            continue;
        };
        if meta.is_dir() {
            fs::remove_dir_all(path)?;
        } else if meta.is_file() {
            fs::remove_file(path)?;
        }
    }
    Ok(files)
}

/// Parses a Claude Code `.jsonl` session file into a unified [`Transcript`].
pub fn parse_claude_transcript(id: &str, jsonl: &str, size_bytes: Option<u64>) -> Transcript {
    let mut turns: Vec<Turn> = Vec::new();
    let mut cwd: Option<PathBuf> = None;
    let mut title: Option<String> = None;
    let mut created_at: Option<u64> = None;
    let mut updated_at: Option<u64> = None;

    for line in jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if cwd.is_none()
            && let Some(dir) = record["cwd"].as_str().filter(|s| !s.is_empty())
        {
            cwd = Some(PathBuf::from(dir));
        }
        if let Some(ts) = record["timestamp"].as_str().and_then(seconds) {
            created_at = Some(created_at.map_or(ts, |prev| prev.min(ts)));
            updated_at = Some(updated_at.map_or(ts, |prev| prev.max(ts)));
        }
        match text(&record, "type") {
            "summary" => {
                if let Some(s) = record["summary"].as_str().filter(|s| !s.is_empty()) {
                    title = Some(s.to_owned());
                }
            }
            "user" => {
                if record["isMeta"].as_bool().unwrap_or(false) {
                    continue;
                }
                let content = &record["message"]["content"];
                let mut user_blocks = Vec::new();
                let mut tool_results = Vec::new();
                match content {
                    Value::String(s) if !s.is_empty() => {
                        user_blocks.push(Content::Text(s.clone()));
                    }
                    Value::Array(blocks) => {
                        for block in blocks {
                            match text(block, "type") {
                                "text" => {
                                    let t = text(block, "text");
                                    if !t.is_empty() {
                                        user_blocks.push(Content::Text(t.to_owned()));
                                    }
                                }
                                "image" => {
                                    let src = &block["source"];
                                    let data = text(src, "data");
                                    let media_type = text(src, "media_type");
                                    if !data.is_empty() && !media_type.is_empty() {
                                        user_blocks.push(Content::Image {
                                            data: data.to_owned(),
                                            media_type: media_type.to_owned(),
                                        });
                                    }
                                }
                                "tool_result" => {
                                    tool_results.push(Event::ToolResult {
                                        id: text(block, "tool_use_id").to_owned(),
                                        output: claude::output(&block["content"]),
                                        failed: block["is_error"].as_bool().unwrap_or(false),
                                    });
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
                if !tool_results.is_empty() {
                    let turn = ensure_turn(&mut turns);
                    turn.events.extend(tool_results);
                }
                if !user_blocks.is_empty() {
                    if title.is_none() {
                        title = user_blocks.iter().find_map(|block| match block {
                            Content::Text(t) => snippet(t),
                            _ => None,
                        });
                    }
                    turns.push(Turn {
                        user: Some(Message {
                            content: user_blocks,
                        }),
                        events: Vec::new(),
                    });
                }
            }
            "assistant" => {
                let Some(blocks) = record["message"]["content"].as_array() else {
                    continue;
                };
                let mut events = Vec::new();
                for block in blocks {
                    match text(block, "type") {
                        "text" => {
                            let t = text(block, "text");
                            if !t.is_empty() {
                                events.push(Event::Text(t.to_owned()));
                            }
                        }
                        "thinking" => {
                            let t = text(block, "thinking");
                            if !t.is_empty() {
                                events.push(Event::Thinking(t.to_owned()));
                            }
                        }
                        "tool_use" => {
                            let name = text(block, "name");
                            let input = &block["input"];
                            let action = claude::action(name, input)
                                .unwrap_or_else(|| Action::Other(name.to_owned()));
                            events.push(Event::ToolCall {
                                id: text(block, "id").to_owned(),
                                action,
                                name: name.to_owned(),
                                input: input.clone(),
                                diffs: claude::diffs(name, input),
                            });
                            if name == "TodoWrite"
                                && let Some(plan) = claude::plan_from_todos(input)
                            {
                                events.push(Event::Plan(plan));
                            }
                        }
                        _ => {}
                    }
                }
                if !events.is_empty() {
                    ensure_turn(&mut turns).events.extend(events);
                }
            }
            _ => {}
        }
    }

    Transcript {
        info: SessionInfo {
            id: id.to_owned(),
            title,
            cwd,
            created_at,
            updated_at,
            size_bytes,
        },
        turns,
    }
}

/// Parses a Codex `thread/list` JSON-RPC response into [`SessionInfo`] entries.
pub fn parse_codex_list(response: &Value) -> Result<Vec<SessionInfo>, Error> {
    let result = rpc_result(response)?;
    let data = result["data"]
        .as_array()
        .ok_or_else(|| Error::ErrandFailed("Codex thread/list returned no data array".into()))?;
    Ok(data.iter().filter_map(codex_thread_info).collect())
}

/// Parses a Codex `thread/read` (`includeTurns: true`) JSON-RPC response into
/// a unified [`Transcript`].
pub fn parse_codex_transcript(response: &Value) -> Result<Transcript, Error> {
    let result = rpc_result(response)?;
    let thread = &result["thread"];
    let info = codex_thread_info(thread)
        .ok_or_else(|| Error::ErrandFailed("Codex thread/read returned no thread".into()))?;
    let mut turns = Vec::new();
    for raw_turn in thread["turns"].as_array().into_iter().flatten() {
        let mut user = None;
        let mut events = Vec::new();
        for item in raw_turn["items"].as_array().into_iter().flatten() {
            let kind = text(item, "type");
            match kind {
                "userMessage" => {
                    let blocks: Vec<Content> = item["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|part| match text(part, "type") {
                            "text" => Some(Content::Text(text(part, "text").to_owned())),
                            "image" => parse_data_uri(text(part, "url")),
                            _ => None,
                        })
                        .collect();
                    if !blocks.is_empty() {
                        user = Some(Message { content: blocks });
                    }
                }
                "agentMessage" => {
                    let t = text(item, "text");
                    if !t.is_empty() {
                        events.push(Event::Text(t.to_owned()));
                    }
                }
                "reasoning" => {
                    let r = codex::reasoning(item);
                    if !r.is_empty() {
                        events.push(Event::Thinking(r));
                    }
                }
                "commandExecution" | "fileChange" | "mcpToolCall" | "webSearch" => {
                    let id = text(item, "id").to_owned();
                    events.push(Event::ToolCall {
                        id: id.clone(),
                        action: codex::item_action(kind, item),
                        name: kind.to_owned(),
                        input: item.clone(),
                        diffs: codex::item_diffs(kind, item),
                    });
                    events.push(Event::ToolResult {
                        id,
                        output: codex::output(item),
                        failed: codex::failed(item),
                    });
                }
                "plan" => {
                    let explanation = item["text"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    if explanation.is_some() {
                        events.push(Event::Plan(Plan {
                            explanation,
                            steps: Vec::new(),
                        }));
                    }
                }
                _ => {}
            }
        }
        turns.push(Turn { user, events });
    }
    Ok(Transcript { info, turns })
}

/// Parses an Antigravity `session/list` JSON-RPC response into [`SessionInfo`]
/// entries.
pub fn parse_antigravity_list(response: &Value) -> Result<Vec<SessionInfo>, Error> {
    let result = rpc_result(response)?;
    let sessions = result["sessions"].as_array().ok_or_else(|| {
        Error::ErrandFailed("Antigravity session/list returned no sessions array".into())
    })?;
    Ok(sessions
        .iter()
        .filter_map(|entry| {
            let id = text(entry, "sessionId");
            if id.is_empty() {
                return None;
            }
            let title = entry["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let cwd = entry["cwd"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let created_at = entry["createdAt"].as_str().and_then(seconds);
            let updated_at = entry["updatedAt"].as_str().and_then(seconds);
            Some(SessionInfo {
                id: id.to_owned(),
                title,
                cwd,
                created_at,
                updated_at,
                size_bytes: None,
            })
        })
        .collect())
}

/// Parses replayed `session/update` notifications from Antigravity's
/// `session/load` into a unified [`Transcript`].
pub fn parse_antigravity_load(
    id: &str,
    notifications: &[Value],
    info: Option<SessionInfo>,
) -> Transcript {
    let mut turns: Vec<Turn> = Vec::new();
    let mut user_text = String::new();
    let mut user_extra: Vec<Content> = Vec::new();
    let mut said = String::new();
    let mut thought = String::new();
    let mut tools = HashSet::new();

    let flush_user = |turns: &mut Vec<Turn>, text_buf: &mut String, extra: &mut Vec<Content>| {
        if text_buf.is_empty() && extra.is_empty() {
            return;
        }
        let mut content = Vec::new();
        content.append(extra);
        if !text_buf.is_empty() {
            content.push(Content::Text(std::mem::take(text_buf)));
        }
        turns.push(Turn {
            user: Some(Message { content }),
            events: Vec::new(),
        });
    };
    let flush_agent = |turns: &mut Vec<Turn>, thought_buf: &mut String, said_buf: &mut String| {
        if thought_buf.is_empty() && said_buf.is_empty() {
            return;
        }
        let turn = ensure_turn(turns);
        if !thought_buf.is_empty() {
            turn.events
                .push(Event::Thinking(std::mem::take(thought_buf)));
        }
        if !said_buf.is_empty() {
            turn.events.push(Event::Text(std::mem::take(said_buf)));
        }
    };

    for message in notifications {
        if text(message, "method") != "session/update" {
            continue;
        }
        let update = &message["params"]["update"];
        let kind = text(update, "sessionUpdate");
        let content = &update["content"];
        match kind {
            "user_message_chunk" => {
                flush_agent(&mut turns, &mut thought, &mut said);
                match text(content, "type") {
                    "image" => {
                        let data = text(content, "data");
                        let mime = text(content, "mimeType");
                        if !data.is_empty() && !mime.is_empty() {
                            if !user_text.is_empty() {
                                user_extra.push(Content::Text(std::mem::take(&mut user_text)));
                            }
                            user_extra.push(Content::Image {
                                data: data.to_owned(),
                                media_type: mime.to_owned(),
                            });
                        }
                    }
                    _ => user_text.push_str(text(content, "text")),
                }
            }
            "agent_message_chunk" => {
                flush_user(&mut turns, &mut user_text, &mut user_extra);
                if !thought.is_empty() {
                    flush_agent(&mut turns, &mut thought, &mut said);
                }
                said.push_str(text(content, "text"));
            }
            "agent_thought_chunk" => {
                flush_user(&mut turns, &mut user_text, &mut user_extra);
                if !said.is_empty() {
                    flush_agent(&mut turns, &mut thought, &mut said);
                }
                thought.push_str(text(content, "text"));
            }
            "tool_call" | "tool_call_update" => {
                flush_user(&mut turns, &mut user_text, &mut user_extra);
                flush_agent(&mut turns, &mut thought, &mut said);
                let turn = ensure_turn(&mut turns);
                let call_id = text(update, "toolCallId");
                if tools.insert(call_id.to_owned()) {
                    let name = antigravity::tool(update);
                    let action = antigravity::action(update)
                        .unwrap_or_else(|| Action::Other(name.to_owned()));
                    let raw = antigravity::input(update);
                    turn.events.push(Event::ToolCall {
                        id: call_id.to_owned(),
                        action,
                        name: name.to_owned(),
                        input: raw.clone(),
                        diffs: antigravity::diffs(update),
                    });
                    if name == "update_steps"
                        && let Some(plan) = antigravity::plan_from_steps(raw)
                    {
                        turn.events.push(Event::Plan(plan));
                    }
                }
                let status = text(update, "status");
                if ["completed", "failed"].contains(&status) {
                    tools.remove(call_id);
                    turn.events.push(Event::ToolResult {
                        id: call_id.to_owned(),
                        output: antigravity::output(update),
                        failed: status == "failed",
                    });
                }
            }
            "plan" => {
                flush_user(&mut turns, &mut user_text, &mut user_extra);
                flush_agent(&mut turns, &mut thought, &mut said);
                let steps = update["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|entry| Step {
                        description: text(entry, "content").to_owned(),
                        status: step_status(text(entry, "status")),
                    })
                    .collect();
                ensure_turn(&mut turns).events.push(Event::Plan(Plan {
                    explanation: None,
                    steps,
                }));
            }
            "usage_update" => {
                flush_user(&mut turns, &mut user_text, &mut user_extra);
                flush_agent(&mut turns, &mut thought, &mut said);
                if let Some(size) = update["size"].as_u64().filter(|&s| s > 0) {
                    let used = update["used"].as_u64().unwrap_or(0);
                    ensure_turn(&mut turns)
                        .events
                        .push(Event::Context(Context { used, size }));
                }
            }
            _ => {}
        }
    }
    flush_user(&mut turns, &mut user_text, &mut user_extra);
    flush_agent(&mut turns, &mut thought, &mut said);

    let mut info = info.unwrap_or(SessionInfo {
        id: id.to_owned(),
        title: None,
        cwd: None,
        created_at: None,
        updated_at: None,
        size_bytes: None,
    });
    if info.title.is_none() {
        info.title = turns.iter().find_map(|t| {
            t.user.as_ref().and_then(|m| {
                m.content.iter().find_map(|c| match c {
                    Content::Text(t) => snippet(t),
                    _ => None,
                })
            })
        });
    }
    Transcript { info, turns }
}

fn codex_thread_info(thread: &Value) -> Option<SessionInfo> {
    let id = text(thread, "id");
    if id.is_empty() {
        return None;
    }
    let title = thread["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| snippet(text(thread, "preview")));
    let cwd = thread["cwd"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let created_at = thread["createdAt"].as_u64();
    let updated_at = thread["updatedAt"].as_u64();
    let size_bytes = thread["path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .and_then(|p| fs::metadata(p).ok())
        .map(|m| m.len());
    Some(SessionInfo {
        id: id.to_owned(),
        title,
        cwd,
        created_at,
        updated_at,
        size_bytes,
    })
}

fn rpc_result(response: &Value) -> Result<&Value, Error> {
    if let Some(error) = response.get("error") {
        let msg = text(error, "message");
        return Err(Error::ErrandFailed(if msg.is_empty() {
            error.to_string()
        } else {
            msg.to_owned()
        }));
    }
    response
        .get("result")
        .ok_or_else(|| Error::ErrandFailed("missing JSON-RPC result".into()))
}

fn parse_data_uri(url: &str) -> Option<Content> {
    let rest = url.strip_prefix("data:")?;
    let (media_type, data) = rest.split_once(";base64,")?;
    (!media_type.is_empty() && !data.is_empty()).then(|| Content::Image {
        data: data.to_owned(),
        media_type: media_type.to_owned(),
    })
}

fn ensure_turn(turns: &mut Vec<Turn>) -> &mut Turn {
    if turns.is_empty() {
        turns.push(Turn {
            user: None,
            events: Vec::new(),
        });
    }
    turns.last_mut().expect("turns is non-empty")
}

fn snippet(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut out: String = line.chars().take(120).collect();
    if line.chars().count() > 120 {
        out.push('…');
    }
    Some(out)
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

fn is_real_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
}

fn is_real_entry(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink())
}

#[cfg(feature = "run")]
fn find_claude_jsonl(home: &Path, id: &str) -> Option<PathBuf> {
    let projects = home.join(".claude/projects");
    let entries = fs::read_dir(&projects).ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        if !is_real_dir(&dir) {
            continue;
        }
        let candidate = dir.join(format!("{id}.jsonl"));
        if is_real_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn matches_codex_session(file_name: &str, id: &str) -> bool {
    let stem = file_name.strip_suffix(".jsonl").unwrap_or(file_name);
    stem == id || stem.ends_with(&format!("-{id}"))
}

fn collect_matching_files(dir: &Path, id: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            collect_matching_files(&path, id, out);
        } else if meta.is_file() && matches_codex_session(&entry.file_name().to_string_lossy(), id)
        {
            out.push(path);
        }
    }
}

fn path_size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_file() {
        return meta.len();
    }
    if meta.is_dir() {
        let Ok(entries) = fs::read_dir(path) else {
            return 0;
        };
        return entries.flatten().map(|e| path_size(&e.path())).sum();
    }
    0
}

#[cfg(feature = "run")]
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        let target = dst.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_all(&path, &target)?;
        } else if meta.is_file() {
            fs::copy(&path, target)?;
        }
    }
    Ok(())
}

/// Generates a random RFC 4122 UUID v4 using standard library entropy.
#[cfg(feature = "run")]
fn new_uuid_v4() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut bytes = [0u8; 16];
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    for (i, chunk) in bytes.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u128(nanos);
        hasher.write_usize(i);
        *chunk = hasher.finish().to_le_bytes();
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}
