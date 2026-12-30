//! What the agent may do: the permissions of a conversation, the rules they
//! hold, the actions an agent asks for, and what the rules decide for each.

use std::path::{Component, Path, PathBuf};

/// What the agent may do without asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permissions {
    /// Everything, without asking: every action, every tool, searching the
    /// web, and spawning subagents.
    Everything,
    /// What the rules decide. What no rule covers is asked, and is denied
    /// in a one-shot run, where nobody answers. With no rule, the agent may
    /// not even read the files of its folder.
    Restricted {
        /// Permission rules evaluated with strictest-wins precedence.
        rules: Vec<Rule>,
        /// Whether the agent may search the web. A search is allowed or
        /// denied, and never asked: some CLIs cannot ask before one.
        search: bool,
        /// Whether the agent may spawn or manage subagents. Subagents are
        /// allowed or denied, and never asked: some CLIs cannot ask before
        /// one.
        subagents: bool,
    },
}

impl Default for Permissions {
    fn default() -> Permissions {
        Permissions::Restricted {
            rules: Vec::new(),
            search: false,
            subagents: false,
        }
    }
}

/// A rule: the actions it covers, and what it decides for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// Action kind and optional target covered by this rule.
    pub covers: Covers,
    /// Decision returned when this rule covers an action.
    pub decision: Ruling,
}

/// The actions that a rule covers. One that has no target covers every
/// action of its kind.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Covers {
    /// Reading the file at this path, or anything in the folder at this
    /// path. A path that has no root starts at the folder of the
    /// conversation.
    Read(Option<PathBuf>),
    /// Creating, changing, moving or deleting what is at this path, as for
    /// reading.
    Write(Option<PathBuf>),
    /// Running a command that starts with these words. A command is covered
    /// by its words only when it is plain: words alone, with nothing that a
    /// shell reads as an operator, a redirection or an expansion. A command
    /// that is not plain is covered only by a rule that has no words, and is
    /// asked at least when a rule with words denies or asks: it may run
    /// those words. A rule covers a command that runs another, such as
    /// `env` or `xargs`, by the words of the one that runs.
    Command(Option<Vec<String>>),
    /// Fetching from this domain, or from one of its subdomains.
    Fetch(Option<String>),
    /// Using a tool of this MCP server, or this one tool of it.
    Mcp {
        /// Optional MCP server name; `None` matches any server.
        server: Option<String>,
        /// Optional MCP tool name; `None` matches any tool on the server.
        tool: Option<String>,
    },
}

/// What a rule decides. Where several rules cover an action, the strictest
/// decides, whatever their order: deny, then ask, then allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Ruling {
    /// Allow the action without prompting.
    Allow,
    /// Ask the caller in a chat, or deny in a one-shot run.
    Ask,
    /// Deny the action immediately.
    Deny,
}

/// What the agent asks to do, in the terms that all CLIs share.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Action {
    /// To read this file.
    Read(PathBuf),
    /// To list this folder, or to search what it holds.
    Look(PathBuf),
    /// To create, change, move or delete these files.
    Write(Vec<PathBuf>),
    /// To run this command line.
    Command(String),
    /// To fetch from this URL.
    Fetch(String),
    /// To search the web for this.
    Search(String),
    /// To use this tool of this MCP server.
    Mcp {
        /// Name of the MCP server.
        server: String,
        /// Name of the tool on that MCP server.
        tool: String,
    },
    /// To use a tool of the CLI's own that is none of these, which has
    /// this name.
    Other(String),
}

impl Action {
    /// Whether the action names what it acts on, so that it can be told
    /// from others of its kind. A tool of the CLI's own names nothing.
    pub(crate) fn named(&self) -> bool {
        match self {
            // No path is the folder of the conversation.
            Action::Look(_) => true,
            Action::Read(path) => !path.as_os_str().is_empty(),
            Action::Write(paths) => {
                let named = |path: &PathBuf| !path.as_os_str().is_empty();
                !paths.is_empty() && paths.iter().all(named)
            }
            Action::Command(text) | Action::Fetch(text) | Action::Search(text) => {
                !text.trim().is_empty()
            }
            Action::Mcp { server, tool } => !server.is_empty() && !tool.is_empty(),
            Action::Other(_) => false,
        }
    }
}

impl Permissions {
    /// What these permissions decide for an action of a conversation that
    /// takes place in this folder. The matching goes by names: what a path
    /// leads to through a link of the file system is not followed.
    pub fn decide(&self, action: &Action, folder: &Path) -> Ruling {
        let (rules, search) = match self {
            Permissions::Everything => return Ruling::Allow,
            Permissions::Restricted { rules, search, .. } => (rules, *search),
        };
        // The strictest decision of the rules that cover an action, if any
        // does.
        let ruled = |covered: &dyn Fn(&Covers) -> bool| {
            let covering = rules.iter().filter(|rule| covered(&rule.covers));
            covering.map(|rule| rule.decision).max()
        };
        let reading = |path: &Path| {
            let path = placed(folder, path);
            ruled(&|covers| matches!(covers, Covers::Read(under) if within(&path, under, folder)))
        };
        let decided = match action {
            Action::Read(path) if path.as_os_str().is_empty() => {
                ruled(&|covers| matches!(covers, Covers::Read(None)))
            }
            Action::Read(path) => reading(path),
            // What the folder holds may be shown: a rule that denies or asks
            // for anything in it counts too.
            Action::Look(path) => {
                let looked = placed(folder, path);
                let inside = rules.iter().filter(|rule| {
                    let held = |under: &PathBuf| placed(folder, under).starts_with(&looked);
                    rule.decision != Ruling::Allow
                        && matches!(&rule.covers, Covers::Read(Some(under)) if held(under))
                });
                reading(path).max(inside.map(|rule| rule.decision).max())
            }
            Action::Write(paths) => {
                let written = paths.iter().map(|path| {
                    let covered = if path.as_os_str().is_empty() {
                        ruled(&|covers| matches!(covers, Covers::Write(None)))
                    } else {
                        let path = placed(folder, path);
                        ruled(&|covers| {
                            matches!(covers, Covers::Write(under) if within(&path, under, folder))
                        })
                    };
                    covered.unwrap_or(Ruling::Ask)
                });
                written.max()
            }
            Action::Command(line) => match plain(line) {
                Some(words) => ruled(&|covers| match covers {
                    Covers::Command(None) => true,
                    Covers::Command(Some(first)) => !first.is_empty() && words.starts_with(first),
                    _ => false,
                }),
                None => {
                    let wary = rules.iter().any(|rule| {
                        rule.decision != Ruling::Allow
                            && matches!(&rule.covers, Covers::Command(Some(first)) if !first.is_empty())
                    });
                    let covered = ruled(&|covers| matches!(covers, Covers::Command(None)));
                    covered.max(wary.then_some(Ruling::Ask))
                }
            },
            Action::Fetch(url) => match host(url) {
                Some(host) => ruled(&|covers| match covers {
                    Covers::Fetch(None) => true,
                    Covers::Fetch(Some(domain)) => {
                        let domain = domain.strip_suffix('.').unwrap_or(domain);
                        let domain = domain.to_ascii_lowercase();
                        !domain.is_empty()
                            && (host == domain || host.ends_with(&format!(".{domain}")))
                    }
                    _ => false,
                }),
                None => {
                    let wary = rules.iter().any(|rule| {
                        rule.decision != Ruling::Allow
                            && matches!(rule.covers, Covers::Fetch(Some(_)))
                    });
                    let covered = ruled(&|covers| matches!(covers, Covers::Fetch(None)));
                    covered.max(wary.then_some(Ruling::Ask))
                }
            },
            Action::Search(_) if search => Some(Ruling::Allow),
            Action::Search(_) => Some(Ruling::Deny),
            Action::Mcp { server, tool } => {
                let covered = ruled(&|covers| match covers {
                    Covers::Mcp {
                        server: named,
                        tool: one,
                    } => {
                        named
                            .as_ref()
                            .is_none_or(|named| !server.is_empty() && named == server)
                            && one
                                .as_ref()
                                .is_none_or(|one| !tool.is_empty() && one == tool)
                    }
                    _ => false,
                });
                let wary = (server.is_empty() || tool.is_empty())
                    && rules.iter().any(|rule| match &rule.covers {
                        Covers::Mcp {
                            server: named,
                            tool: one,
                        } if rule.decision != Ruling::Allow => {
                            let server_ok = server.is_empty()
                                || named.as_ref().is_none_or(|named| named == server);
                            let tool_ok =
                                tool.is_empty() || one.as_ref().is_none_or(|one| one == tool);
                            server_ok && tool_ok
                        }
                        _ => false,
                    });
                covered.max(wary.then_some(Ruling::Ask))
            }
            Action::Other(_) => None,
        };
        decided.unwrap_or(Ruling::Ask)
    }

    /// Whether the agent may search the web.
    pub(crate) fn search(&self) -> bool {
        match self {
            Permissions::Everything => true,
            Permissions::Restricted { search, .. } => *search,
        }
    }

    /// Whether the agent may spawn or manage subagents.
    pub(crate) fn subagents(&self) -> bool {
        match self {
            Permissions::Everything => true,
            Permissions::Restricted { subagents, .. } => *subagents,
        }
    }
}

/// Whether a path is the one of a rule, or lies in it. A rule that names no
/// path covers them all.
fn within(path: &Path, under: &Option<PathBuf>, folder: &Path) -> bool {
    under
        .as_ref()
        .is_none_or(|under| path.starts_with(placed(folder, under)))
}

/// A path from the root, with no `.` and no `..`: one that has no root
/// starts at the folder.
fn placed(folder: &Path, path: &Path) -> PathBuf {
    let mut placed = PathBuf::new();
    for component in folder.join(path).components() {
        match component {
            Component::ParentDir => {
                placed.pop();
            }
            Component::CurDir => {}
            other => placed.push(other),
        }
    }
    placed
}

/// The words of a plain command line: words alone, quoted or not, with
/// nothing that a shell reads as an operator, a redirection, a comment or
/// an expansion. `None` for any other line, and for one with no word.
pub(crate) fn plain(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    // The word that is read, if one has started.
    let mut word: Option<String> = None;
    let mut characters = line.chars();
    while let Some(character) = characters.next() {
        match character {
            ' ' | '\t' => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_with(String::new);
                loop {
                    match characters.next()? {
                        '\'' => break,
                        quoted => word.push(quoted),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_with(String::new);
                loop {
                    match characters.next()? {
                        '"' => break,
                        // What a shell expands, or reads as an escape, there.
                        '$' | '`' | '\\' | '!' => return None,
                        quoted => word.push(quoted),
                    }
                }
            }
            '\\' => match characters.next()? {
                '\n' => return None,
                escaped => word.get_or_insert_with(String::new).push(escaped),
            },
            ';' | '&' | '|' | '<' | '>' | '(' | ')' | '$' | '`' | '{' | '}' | '*' | '?' | '['
            | ']' | '~' | '#' | '!' | '\n' | '\r' => return None,
            // A variable that the command is given, before its name.
            '=' if words.is_empty() => return None,
            other => word.get_or_insert_with(String::new).push(other),
        }
    }
    words.extend(word);
    (!words.is_empty()).then_some(words)
}

/// The host that a URL names, in lower case, without a trailing root dot.
/// `None` for a URL that holds what programs read in different ways, such
/// as a backslash, multiple `@` in the authority, or malformed brackets.
fn host(url: &str) -> Option<String> {
    let odd =
        |character: char| character == '\\' || character.is_whitespace() || character.is_control();
    if url.chars().any(odd) {
        return None;
    }
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = match authority.split_once('@') {
        Some((_, after)) if after.contains('@') => return None,
        Some((_, after)) => after,
        None => authority,
    };
    let host = match host.strip_prefix('[') {
        Some(bracketed) => {
            let (addr, tail) = bracketed.split_once(']')?;
            if !tail.is_empty() && !tail.starts_with(':') {
                return None;
            }
            addr
        }
        None => host.split(':').next()?,
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    (!host.is_empty() && !host.ends_with('.')).then(|| host.to_ascii_lowercase())
}

#[cfg(feature = "serde")]
mod serde_impl {
    use std::collections::BTreeMap;
    use std::fmt;
    use std::path::PathBuf;

    use serde::de::value::MapAccessDeserializer;
    use serde::de::{Error, MapAccess, Unexpected, Visitor};
    use serde::ser::SerializeStruct;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{Covers, Permissions, Rule, Ruling};

    impl Serialize for Permissions {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            match self {
                Permissions::Everything => serializer.serialize_str("everything"),
                Permissions::Restricted {
                    rules,
                    search,
                    subagents,
                } => {
                    let mut state = serializer.serialize_struct("Permissions", 3)?;
                    state.serialize_field("rules", rules)?;
                    state.serialize_field("search", search)?;
                    state.serialize_field("subagents", subagents)?;
                    state.end()
                }
            }
        }
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RulesData {
        List(Vec<Rule>),
        Map(BTreeMap<String, Rule>),
    }

    impl Default for RulesData {
        fn default() -> Self {
            Self::List(Vec::new())
        }
    }

    impl<'de> Deserialize<'de> for Permissions {
        fn deserialize<D: Deserializer<'de>>(data: D) -> Result<Permissions, D::Error> {
            struct Written;
            impl<'de> Visitor<'de> for Written {
                type Value = Permissions;

                fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                    formatter.write_str(
                        "\"everything\", or a table with `rules`, `search` and `subagents`",
                    )
                }

                fn visit_str<E: Error>(self, word: &str) -> Result<Permissions, E> {
                    match word {
                        "everything" => Ok(Permissions::Everything),
                        _ => Err(E::invalid_value(Unexpected::Str(word), &self)),
                    }
                }

                fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Permissions, M::Error> {
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Keys {
                        #[serde(default)]
                        rules: RulesData,
                        #[serde(default)]
                        search: bool,
                        #[serde(default)]
                        subagents: bool,
                    }
                    let keys = Keys::deserialize(MapAccessDeserializer::new(map))?;
                    let rules = match keys.rules {
                        RulesData::List(rules) => rules,
                        RulesData::Map(rules) => rules.into_values().collect(),
                    };
                    Ok(Permissions::Restricted {
                        rules,
                        search: keys.search,
                        subagents: keys.subagents,
                    })
                }
            }
            data.deserialize_any(Written)
        }
    }

    impl Serialize for Rule {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            #[derive(Serialize)]
            struct Keys<'a> {
                kind: &'static str,
                #[serde(skip_serializing_if = "Option::is_none")]
                path: Option<&'a PathBuf>,
                #[serde(skip_serializing_if = "Option::is_none")]
                command: Option<String>,
                #[serde(skip_serializing_if = "Option::is_none")]
                domain: Option<&'a str>,
                #[serde(skip_serializing_if = "Option::is_none")]
                server: Option<&'a str>,
                #[serde(skip_serializing_if = "Option::is_none")]
                tool: Option<&'a str>,
                decision: Ruling,
            }
            let mut keys = Keys {
                kind: "",
                path: None,
                command: None,
                domain: None,
                server: None,
                tool: None,
                decision: self.decision,
            };
            match &self.covers {
                Covers::Read(path) => {
                    keys.kind = "read";
                    keys.path = path.as_ref();
                }
                Covers::Write(path) => {
                    keys.kind = "write";
                    keys.path = path.as_ref();
                }
                Covers::Command(words) => {
                    keys.kind = "command";
                    keys.command = words.as_ref().map(|words| words.join(" "));
                }
                Covers::Fetch(domain) => {
                    keys.kind = "fetch";
                    keys.domain = domain.as_deref();
                }
                Covers::Mcp { server, tool } => {
                    keys.kind = "mcp";
                    keys.server = server.as_deref();
                    keys.tool = tool.as_deref();
                }
            }
            keys.serialize(serializer)
        }
    }

    impl<'de> Deserialize<'de> for Rule {
        fn deserialize<D: Deserializer<'de>>(data: D) -> Result<Rule, D::Error> {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Keys {
                kind: String,
                path: Option<PathBuf>,
                command: Option<String>,
                domain: Option<String>,
                server: Option<String>,
                tool: Option<String>,
                decision: Ruling,
            }
            let keys = Keys::deserialize(data)?;
            let targets = [
                ("path", keys.path.is_some(), ["read", "write"].as_slice()),
                ("command", keys.command.is_some(), &["command"]),
                ("domain", keys.domain.is_some(), &["fetch"]),
                ("server", keys.server.is_some(), &["mcp"]),
                ("tool", keys.tool.is_some(), &["mcp"]),
            ];
            let kind = keys.kind.as_str();
            for (key, given, kinds) in targets {
                if given && !kinds.contains(&kind) {
                    let kinds = kinds.join("` or `");
                    let wrong = format!("`{key}` is for a rule of kind `{kinds}`");
                    return Err(D::Error::custom(wrong));
                }
            }
            let words = |command: String| {
                let words: Vec<String> = command.split_whitespace().map(String::from).collect();
                match words.is_empty() {
                    true => Err(D::Error::custom("`command` holds no word")),
                    false => Ok(words),
                }
            };
            let covers = match kind {
                "read" => Covers::Read(keys.path),
                "write" => Covers::Write(keys.path),
                "command" => Covers::Command(keys.command.map(words).transpose()?),
                "fetch" => Covers::Fetch(keys.domain),
                "mcp" => Covers::Mcp {
                    server: keys.server,
                    tool: keys.tool,
                },
                other => {
                    let kinds = &["read", "write", "command", "fetch", "mcp"];
                    return Err(D::Error::unknown_variant(other, kinds));
                }
            };
            Ok(Rule {
                covers,
                decision: keys.decision,
            })
        }
    }
}
