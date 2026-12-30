//! What is done with the account that a home folder holds: signing in,
//! reading whether it is signed in and the limits of its plan, and signing
//! out. Each CLI does each of them with a program of its own, which an
//! errand speaks to and reads.

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::Value;

use crate::{Cli, Error, Limit, antigravity, claude, codex};

/// Warning shown when a CLI is authenticated via a pay-as-you-go API key
/// instead of a subscription login.
pub const API_KEY_WARNING: &str = "Using an API key instead of a subscription login is discouraged \
    because pay-as-you-go API billing typically costs more than a subscription.";

/// How a CLI is authenticated.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum AuthMode {
    /// Authenticated with a subscription login (recommended).
    Subscription,
    /// Authenticated with a pay-as-you-go API key (allowed, but discouraged).
    ApiKey {
        /// Environment variable supplying the API key, when known.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        source: Option<String>,
        /// Advisory warning explaining why subscription logins are preferred.
        warning: String,
    },
    /// Not signed in.
    SignedOut,
}

/// Installation, version, and authentication status of a CLI binary.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CliStatus {
    /// CLI that was probed.
    pub cli: Cli,
    /// Program path or binary name checked.
    pub program: PathBuf,
    /// Whether the binary could be invoked.
    pub installed: bool,
    /// First non-empty line reported by `<program> --version`, when installed.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub version: Option<String>,
    /// Detected authentication mode (subscription preferred over API key).
    pub auth: AuthMode,
}

/// What is done with the account of a home folder.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Operation {
    /// Sign in, in place of the account that the home holds, if any.
    SignIn,
    /// Read whether the home is signed in, and the limits of its plan.
    Read,
    /// Sign out.
    SignOut,
}

/// Where to sign in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Link {
    /// The page to open, in any browser, on any machine.
    pub url: String,
    /// The code to type on that page. `None` when the page gives a code
    /// instead, which goes back to the errand.
    pub code: Option<String>,
}

/// What came of an errand.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Outcome {
    /// The home is signed in.
    SignedIn,
    /// The home is signed out.
    SignedOut,
    /// The home is signed in with a subscription, and these are the limits of
    /// its plan.
    Limits(Vec<Limit>),
    /// Authenticated with a pay-as-you-go API key (allowed, but discouraged).
    ApiKey {
        /// Environment variable supplying the API key, when known.
        #[cfg_attr(
            feature = "serde",
            serde(default, skip_serializing_if = "Option::is_none")
        )]
        source: Option<String>,
        /// Advisory warning explaining why subscription logins are preferred.
        warning: String,
    },
}

/// One errand on the account of a home folder, from the side of whoever
/// starts its program.
///
/// It starts nothing and reads nothing by itself. The caller starts the
/// program of the CLI with [`Errand::arguments`] and its home folder as
/// `HOME`, writes to its standard input the bytes that the errand gives,
/// passes what the program writes on its standard output and its standard
/// error, both on one pipe, to [`Errand::read`], and asks for the outcome
/// once the program has ended.
#[derive(Debug)]
pub struct Errand {
    operation: Operation,
    way: Way,
    /// The ids of the requests of the opening that have no answer yet.
    waiting: Vec<u64>,
    heard: Heard,
    /// The start of a line whose end has not come yet.
    unread: Vec<u8>,
    link: Option<Link>,
}

/// How a CLI does one errand.
#[derive(Debug)]
pub(crate) struct Way {
    pub arguments: Vec<String>,
    /// What to write once the program has started. A message that has an
    /// id is a request, which the program answers.
    pub opening: Vec<Value>,
    /// Whether the program of a sign-in shows a code to type on the page,
    /// alone on the first line of one word after the link.
    pub typed: bool,
    /// What came of the errand, from what the program wrote and whether it
    /// ended well.
    pub outcome: fn(&Heard, bool) -> Result<Outcome, String>,
}

/// What the program of an errand wrote.
#[derive(Debug, Default, Clone)]
pub(crate) struct Heard {
    /// Its lines, without what a terminal reads as an escape.
    pub lines: Vec<String>,
    /// The answers to the requests of the opening, by their ids.
    pub answers: HashMap<u64, Value>,
}

impl Heard {
    /// Why an errand failed, as the program said it last.
    pub fn reason(&self) -> String {
        let lines = self.lines.iter().rev().map(|line| line.trim());
        let said = lines.into_iter().find(|line| !line.is_empty());
        said.unwrap_or("the program ended without saying why")
            .to_owned()
    }

    /// The answer to a request: what it gives, or why it failed.
    pub fn answer(&self, id: u64) -> Result<&Value, String> {
        match self.answers.get(&id) {
            Some(answer) if answer.get("error").is_some() => {
                let error = &answer["error"];
                Err(error["message"]
                    .as_str()
                    .map_or_else(|| error.to_string(), str::to_owned))
            }
            Some(answer) => Ok(&answer["result"]),
            None => Err(self.reason()),
        }
    }
}

/// The outcome of a sign-in, by whether its program ended well.
pub(crate) fn signed_in(heard: &Heard, succeeded: bool) -> Result<Outcome, String> {
    succeeded
        .then_some(Outcome::SignedIn)
        .ok_or_else(|| heard.reason())
}

/// The outcome of a sign-out, by whether its program ended well.
pub(crate) fn signed_out(heard: &Heard, succeeded: bool) -> Result<Outcome, String> {
    succeeded
        .then_some(Outcome::SignedOut)
        .ok_or_else(|| heard.reason())
}

/// The seconds since 1970 of a time as RFC 3339 writes it, such as
/// `2026-12-03T07:14:07Z` or `2026-11-28T10:20:00.18+00:00`. A fraction of a
/// second is dropped.
pub(crate) fn seconds(time: &str) -> Option<u64> {
    let number = |at: usize, length: usize| {
        let slice = time.get(at..at + length)?;
        if !slice.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        slice.parse::<i64>().ok()
    };
    let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    let separated = separators
        .iter()
        .all(|(at, byte)| time.as_bytes().get(*at) == Some(byte));
    let (year, month, day) = (number(0, 4)?, number(5, 2)?, number(8, 2)?);
    let (hour, minute, second) = (number(11, 2)?, number(14, 2)?, number(17, 2)?);
    let rest = time.get(19..)?;
    let zone = match rest.strip_prefix('.') {
        Some(fraction) => {
            let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            &fraction[digits..]
        }
        None => rest,
    };
    let offset = match zone.as_bytes() {
        b"Z" => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let off_h = number(time.len() - 5, 2)?;
            let off_m = number(time.len() - 2, 2)?;
            if !(0..=23).contains(&off_h) || !(0..=59).contains(&off_m) {
                return None;
            }
            let offset = off_h * 3600 + off_m * 60;
            if *sign == b'-' { -offset } else { offset }
        }
        _ => return None,
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max_day = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return None,
    };
    if !separated
        || !(1..=max_day).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
    {
        return None;
    }
    // The days since 1970 of a date of the Gregorian calendar, with years
    // that start in March, so that a leap day ends them.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_cycle - 719_468;
    u64::try_from(days * 86_400 + hour * 3600 + minute * 60 + second - offset).ok()
}

impl Errand {
    /// Prepares an errand on the account of a home folder with this CLI.
    pub fn new(cli: Cli, operation: Operation) -> Errand {
        let way = match cli {
            Cli::ClaudeCode => claude::errand(operation),
            Cli::Codex => codex::errand(operation),
            Cli::Antigravity => antigravity::errand(operation),
        };
        let requests = way
            .opening
            .iter()
            .filter_map(|message| message["id"].as_u64());
        Errand {
            operation,
            waiting: requests.collect(),
            way,
            heard: Heard::default(),
            unread: Vec::new(),
            link: None,
        }
    }

    /// The arguments to start the program with. Which binary to start is
    /// the caller's choice.
    pub fn arguments(&self) -> &[String] {
        &self.way.arguments
    }

    /// What to write once the program has started.
    pub fn opening(&self) -> Vec<u8> {
        crate::lines(&self.way.opening)
    }

    /// Reads bytes that the program wrote, cut anywhere. A line whose end
    /// has not come is kept for the next call.
    pub fn read(&mut self, bytes: &[u8]) {
        let mut searched = self.unread.len();
        let mut buffer = std::mem::take(&mut self.unread);
        buffer.extend_from_slice(bytes);
        let mut start = 0;
        while let Some(offset) = buffer[searched..].iter().position(|byte| *byte == b'\n') {
            let end = searched + offset;
            self.hear(&String::from_utf8_lossy(&buffer[start..end]));
            start = end + 1;
            searched = start;
        }
        buffer.drain(..start);
        self.unread = buffer;
    }

    /// Takes one line of the program.
    fn hear(&mut self, line: &str) {
        if let Some(id) = record(line, &self.waiting, &mut self.heard) {
            self.waiting.retain(|waiting| *waiting != id);
            return;
        }
        let Some(line) = self.heard.lines.last() else {
            return;
        };
        if self.operation == Operation::SignIn {
            match &mut self.link {
                None => {
                    let words = line.split_whitespace();
                    let url = words.into_iter().find(|word| word.starts_with("https://"));
                    // A link may be written as it would be in HTML.
                    let url = url.map(|url| url.replace("&amp;", "&"));
                    self.link = url.map(|url| Link { url, code: None });
                }
                Some(link) if self.way.typed && link.code.is_none() => {
                    let mut words = line.split_whitespace();
                    if let (Some(word), None) = (words.next(), words.next()) {
                        link.code = Some(word.to_owned());
                    }
                }
                Some(_) => {}
            }
        }
    }

    /// Where to sign in, once the program of a sign-in has said it. When
    /// the program shows a code to type on the page, it comes with the link
    /// once the program has shown it too.
    pub fn link(&self) -> Option<&Link> {
        self.link
            .as_ref()
            .filter(|link| !self.way.typed || link.code.is_some())
    }

    /// What to write to give the program the code that the page of a
    /// sign-in gave. What the program wrote before, such as a prompt that
    /// waits for the code, is a line of its own.
    pub fn code(&mut self, code: &str) -> Vec<u8> {
        if !self.unread.is_empty() {
            let line = std::mem::take(&mut self.unread);
            self.hear(&String::from_utf8_lossy(&line));
        }
        format!("{}\n", code.trim()).into_bytes()
    }

    /// Whether the caller has nothing more to write, and closes the
    /// program's input: once each request of the opening has its answer. A
    /// sign-in keeps its input open until its program ends, since it may
    /// wait for a code.
    pub fn done_writing(&self) -> bool {
        self.operation != Operation::SignIn && self.waiting.is_empty()
    }

    /// What came of the errand, once its program has ended, by what it
    /// wrote and whether it ended well. The error says why it failed.
    pub fn outcome(&self, succeeded: bool) -> Result<Outcome, Error> {
        let outcome = if self.unread.is_empty() {
            (self.way.outcome)(&self.heard, succeeded)
        } else {
            let mut heard = self.heard.clone();
            let line = String::from_utf8_lossy(&self.unread);
            record(&line, &self.waiting, &mut heard);
            (self.way.outcome)(&heard, succeeded)
        };
        outcome.map_err(Error::ErrandFailed)
    }
}

/// Records one line of the program: as the answer to a waiting request,
/// returning its id, or as a plain line of output.
fn record(line: &str, waiting: &[u64], heard: &mut Heard) -> Option<u64> {
    if let Ok(message) = serde_json::from_str::<Value>(line) {
        let answered = message["id"]
            .as_u64()
            .filter(|_| message.get("method").is_none());
        if let Some(id) = answered.filter(|id| waiting.contains(id)) {
            heard.answers.insert(id, message);
            return Some(id);
        }
    }
    heard.lines.push(plain(line));
    None
}

/// A line without what a terminal reads as an escape: carriage-return spinner
/// overwrites, colours, or the target of a link that the line shows as text.
pub(crate) fn plain(line: &str) -> String {
    let trimmed = line.trim_end_matches('\r');
    let visible = trimmed.rsplit('\r').next().unwrap_or(trimmed);
    let mut plain = String::new();
    let mut chars = visible.chars().peekable();
    while let Some(char) = chars.next() {
        match (char, chars.peek()) {
            // A control sequence ends with a letter or another final byte.
            ('\u{1b}', Some('[')) => {
                chars.next();
                chars.find(|char| ('@'..='~').contains(char));
            }
            // A command of the operating system ends with a bell, or with
            // an escape and a backslash.
            ('\u{1b}', Some(']')) => {
                while let Some(char) = chars.next() {
                    if char == '\u{7}' || (char == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            (char, _) if char.is_control() && char != '\t' => {}
            (char, _) => plain.push(char),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::seconds;

    /// Day after day, from 1970 to 2400, the start of each day comes a day
    /// after the start of the one before, as a plain count of the calendar
    /// says: leap years, and centuries that are not, included.
    #[test]
    fn each_day_starts_a_day_after_the_one_before() {
        let leap = |year: i64| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let mut expected = 0;
        for year in 1970..2400 {
            for month in 1..=12 {
                let days = match month {
                    2 if leap(year) => 29,
                    2 => 28,
                    4 | 6 | 9 | 11 => 30,
                    _ => 31,
                };
                for day in 1..=days {
                    let time = format!("{year}-{month:02}-{day:02}T00:00:00Z");
                    assert_eq!(seconds(&time), Some(expected), "{time}");
                    expected += 86_400;
                }
            }
        }
    }

    /// The time of day, a fraction of a second and an offset count, as
    /// Python's `datetime` counts them; what is not such a time is none.
    #[test]
    fn a_time_counts_its_hour_and_its_offset() {
        let times = [
            ("2026-11-28T10:20:00.182642+00:00", Some(1_795_861_200)),
            ("2026-12-03T07:14:07Z", Some(1_796_282_047)),
            ("2000-02-29T23:59:59-05:30", Some(951_888_599)),
            ("2024-03-01T00:00:00+14:00", Some(1_709_200_800)),
            ("2026-12-03 07:14:07Z", None),
            ("2026-13-03T07:14:07Z", None),
            ("2026-02-29T00:00:00Z", None),
            ("2026-04-31T00:00:00Z", None),
            ("2026-02-99T00:00:00Z", None),
            ("2026-01-01T24:00:00Z", None),
            ("2026-01-01T00:60:00Z", None),
            ("2026-01-01T00:00:60Z", None),
            ("2026-01-01T00:00:00+24:00", None),
            ("2026-01-01T00:00:00+00:60", None),
            ("2026-01-01T00:00:00.Z", None),
            ("2026-01-01T00:00:00123Z", None),
            ("2026-01-+1T00:00:00Z", None),
            ("2026-12-03T07:14:07", None),
            ("2026-12-03T07:14:07+0100", None),
            ("1969-12-31T23:59:59Z", None),
            ("", None),
        ];
        for (time, expected) in times {
            assert_eq!(seconds(time), expected, "{time}");
        }
    }
}
