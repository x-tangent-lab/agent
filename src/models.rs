//! Discovery of the models and reasoning effort levels each CLI offers.
//!
//! Works at two levels, like [`crate::Errand`]: [`Models`] translates without
//! starting any program, and [`crate::Run::models`] runs the probe with full
//! process cleanup.

use serde_json::{Value, json};

use crate::account::plain;
use crate::json::text;
use crate::{Cli, Error};

/// A model offered by a CLI, along with its supported reasoning effort levels.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ModelInfo {
    /// Identifier passed in [`crate::Conversation::model`] or
    /// [`crate::Session::set_model`].
    pub id: String,
    /// Human-readable display name, if provided by the CLI.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub name: Option<String>,
    /// Short description of the model, if provided by the CLI.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub description: Option<String>,
    /// Reasoning effort levels supported by this model, if reported.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub efforts: Vec<String>,
    /// Default reasoning effort level for this model, if reported.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub default_effort: Option<String>,
    /// Whether the CLI marks this as its default model.
    #[cfg_attr(feature = "serde", serde(default))]
    pub is_default: bool,
}

/// Sans-I/O probe that queries the available models of one CLI.
#[derive(Debug)]
pub struct Models {
    cli: Cli,
    arguments: Vec<String>,
    opening: Vec<Value>,
    done: bool,
    answer: Option<Value>,
    lines: Vec<String>,
    unread: Vec<u8>,
}

impl Models {
    /// Prepares a model-catalog probe for this CLI.
    pub fn new(cli: Cli) -> Models {
        let (arguments, opening, done) = match cli {
            Cli::ClaudeCode => (
                vec![
                    "--print".into(),
                    "--input-format=stream-json".into(),
                    "--output-format=stream-json".into(),
                    "--verbose".into(),
                ],
                vec![json!({
                    "type": "control_request",
                    "request_id": "models",
                    "request": {"subtype": "initialize"},
                })],
                false,
            ),
            Cli::Codex => {
                let client = json!({
                    "name": env!("CARGO_PKG_NAME"),
                    "version": env!("CARGO_PKG_VERSION"),
                });
                (
                    vec!["app-server".into()],
                    vec![
                        json!({"id": 0, "method": "initialize", "params": {"clientInfo": client}}),
                        json!({"method": "initialized"}),
                        json!({"id": 1, "method": "model/list", "params": {}}),
                    ],
                    false,
                )
            }
            Cli::Antigravity => (vec!["models".into()], Vec::new(), true),
        };
        Models {
            cli,
            arguments,
            opening,
            done,
            answer: None,
            lines: Vec::new(),
            unread: Vec::new(),
        }
    }

    /// The arguments to start the program with.
    pub fn arguments(&self) -> &[String] {
        &self.arguments
    }

    /// What to write once the program has started.
    pub fn opening(&self) -> Vec<u8> {
        crate::lines(&self.opening)
    }

    /// Reads bytes that the program wrote, cut anywhere.
    pub fn read(&mut self, bytes: &[u8]) {
        self.unread.extend_from_slice(bytes);
        while let Some(end) = self.unread.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.unread.drain(..=end).collect();
            self.hear(&String::from_utf8_lossy(&line[..end]));
        }
    }

    /// Whether the caller has nothing more to write and can close the
    /// program's input so it exits.
    pub fn done_writing(&self) -> bool {
        self.done
    }

    /// Parses the discovered models once the program has ended.
    pub fn outcome(&self, succeeded: bool) -> Result<Vec<ModelInfo>, Error> {
        let mut lines = self.lines.clone();
        let mut answer = self.answer.clone();
        if !self.unread.is_empty() {
            let tail = String::from_utf8_lossy(&self.unread);
            record(self.cli, &tail, &mut answer, &mut lines);
        }
        let parsed = match self.cli {
            Cli::ClaudeCode => parse_claude(answer.as_ref(), &lines),
            Cli::Codex => parse_codex(answer.as_ref(), &lines),
            Cli::Antigravity => parse_antigravity(&lines, succeeded),
        };
        parsed.map_err(Error::ErrandFailed)
    }

    fn hear(&mut self, line: &str) {
        if record(self.cli, line, &mut self.answer, &mut self.lines) {
            self.done = true;
        }
    }
}

/// Records one line of output. Returns `true` when the expected RPC answer was
/// received.
fn record(cli: Cli, line: &str, answer: &mut Option<Value>, lines: &mut Vec<String>) -> bool {
    if let Ok(message) = serde_json::from_str::<Value>(line) {
        match cli {
            Cli::ClaudeCode
                if text(&message, "type") == "control_response"
                    && text(&message["response"], "request_id") == "models" =>
            {
                *answer = Some(message["response"].clone());
                return true;
            }
            Cli::Codex if message["id"].as_u64() == Some(1) && message.get("method").is_none() => {
                *answer = Some(message);
                return true;
            }
            _ => {}
        }
    }
    // Discard spinner frames separated by carriage returns (preserving CRLF
    // line endings), then strip ANSI terminal escapes.
    let trimmed = line.trim_end_matches('\r');
    let visible = trimmed.rsplit('\r').next().unwrap_or(trimmed);
    lines.push(plain(visible));
    false
}

fn reason(lines: &[String]) -> String {
    lines
        .iter()
        .rev()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or("the program ended without listing models")
        .to_owned()
}

fn parse_claude(answer: Option<&Value>, lines: &[String]) -> Result<Vec<ModelInfo>, String> {
    let Some(response) = answer else {
        return Err(reason(lines));
    };
    if text(response, "subtype") != "success" {
        let msg = text(response, "error");
        return Err(if msg.is_empty() {
            reason(lines)
        } else {
            msg.to_owned()
        });
    }
    let list = response["response"]["models"]
        .as_array()
        .ok_or_else(|| reason(lines))?;
    Ok(list
        .iter()
        .filter_map(|entry| {
            let value = text(entry, "value");
            let resolved = text(entry, "resolvedModel");
            let id = if !value.is_empty() { value } else { resolved };
            if id.is_empty() {
                return None;
            }
            let efforts = entry["supportedEffortLevels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            Some(ModelInfo {
                id: id.to_owned(),
                name: non_empty(entry, "displayName"),
                description: non_empty(entry, "description"),
                efforts,
                default_effort: non_empty(entry, "defaultEffortLevel"),
                is_default: value == "default" || entry["isDefault"].as_bool().unwrap_or(false),
            })
        })
        .collect())
}

fn parse_codex(answer: Option<&Value>, lines: &[String]) -> Result<Vec<ModelInfo>, String> {
    let Some(message) = answer else {
        return Err(reason(lines));
    };
    if let Some(error) = message.get("error") {
        let msg = text(error, "message");
        return Err(if msg.is_empty() {
            error.to_string()
        } else {
            msg.to_owned()
        });
    }
    let list = message["result"]["data"]
        .as_array()
        .ok_or_else(|| reason(lines))?;
    Ok(list
        .iter()
        .filter(|entry| !entry["hidden"].as_bool().unwrap_or(false))
        .filter_map(|entry| {
            let model = text(entry, "model");
            let fallback = text(entry, "id");
            let id = if !model.is_empty() { model } else { fallback };
            if id.is_empty() {
                return None;
            }
            let efforts = entry["supportedReasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|opt| opt["reasoningEffort"].as_str())
                .map(str::to_owned)
                .collect();
            Some(ModelInfo {
                id: id.to_owned(),
                name: non_empty(entry, "displayName"),
                description: non_empty(entry, "description"),
                efforts,
                default_effort: non_empty(entry, "defaultReasoningEffort"),
                is_default: entry["isDefault"].as_bool().unwrap_or(false),
            })
        })
        .collect())
}

fn parse_antigravity(lines: &[String], succeeded: bool) -> Result<Vec<ModelInfo>, String> {
    if !succeeded {
        return Err(reason(lines));
    }
    let mut models = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(id) = parts.next() else {
            continue;
        };
        let valid_id = !id.is_empty()
            && id.contains('-')
            && id.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'/')
            });
        if !valid_id {
            continue;
        }
        let name = parts
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        models.push(ModelInfo {
            id: id.to_owned(),
            name,
            description: None,
            efforts: Vec::new(),
            default_effort: None,
            is_default: false,
        });
    }
    if models.is_empty() {
        return Err(reason(lines));
    }
    Ok(models)
}

fn non_empty(value: &Value, field: &str) -> Option<String> {
    value[field]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
