//! What reading a run from data needs besides the names of its keys: a
//! path that has no root starts where it was written, when the data says
//! where that is, and the permissions of a conversation are a word or a
//! table of rules.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Error, MapAccess, Unexpected, Visitor};
use serde::{Deserialize, Deserializer};

use crate::{Covers, Permissions, Rule, Ruling};

/// The program of a CLI. A name alone is looked for where the system looks
/// for programs, and anything else is a path.
pub(crate) fn program<'de, D: Deserializer<'de>>(data: D) -> Result<Option<PathBuf>, D::Error> {
    let (program, written) = cli_support::written(data)?;
    Ok(Some(match written {
        Some(folder) if program.contains('/') => folder.join(program),
        _ => program.into(),
    }))
}

/// A folder: the one a program starts in, or its home folder.
pub(crate) fn folder<'de, D: Deserializer<'de>>(data: D) -> Result<Option<PathBuf>, D::Error> {
    cli_support::path(data).map(Some)
}

/// The permissions are `"everything"`, or a table: `rules`, each under a
/// name, and `search`.
impl<'de> Deserialize<'de> for Permissions {
    fn deserialize<D: Deserializer<'de>>(data: D) -> Result<Permissions, D::Error> {
        struct Written;
        impl<'de> Visitor<'de> for Written {
            type Value = Permissions;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("\"everything\", or a table with `rules` and `search`")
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
                    rules: BTreeMap<String, Rule>,
                    #[serde(default)]
                    search: bool,
                }
                let keys = Keys::deserialize(MapAccessDeserializer::new(map))?;
                Ok(Permissions::Restricted {
                    rules: keys.rules.into_values().collect(),
                    search: keys.search,
                })
            }
        }
        data.deserialize_any(Written)
    }
}

/// A rule is a table: `kind`, the target that its kind takes if any, and
/// `decision`. A path stays as it is written, since it starts at the folder
/// of the conversation, and a command is its first words, with spaces
/// between them.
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
