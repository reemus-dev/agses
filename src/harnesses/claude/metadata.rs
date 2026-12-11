//! A session's name, times and first prompt, from the ends of its transcript.
//!
//! Derived from the Claude Agent SDK for Python
//! (https://github.com/anthropics/claude-agent-sdk-python), adjusted to match
//! what the TypeScript SDK returns for the same transcripts.
//!
//! Copyright (c) 2025 Anthropic, PBC
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in
//! all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//! SOFTWARE.

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use jiff::Timestamp;
use regex::Regex;

use crate::json::{self, Fields, Record};

/// How much of a transcript's start and end to scan for metadata
const SCAN_BYTES: u64 = 65_536;
const FIRST_PROMPT_LENGTH: usize = 200;

/// Generated user text that is never a session's first prompt
static GENERATED_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^(?:<local-command-stdout>|<session-start-hook>|<system-reminder>|<tick>|<goal>|\[Request interrupted by user[^\]]*\]|\s*<ide_opened_file>(?s:.)*</ide_opened_file>\s*$|\s*<ide_selection>(?s:.)*</ide_selection>\s*$)",
    )
});
static COMMAND_NAME: LazyLock<Regex> =
    LazyLock::new(|| regex(r"<command-name>([^\n\r\x{2028}\x{2029}]*?)</command-name>"));
/// The tags and line breaks Claude Code wraps pasted text in
static PASTED_CONTENT_TAGS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\n{0,2}<pasted_content[^>]*>\n?|\n?</pasted_content[^>]*>\n{0,2}"));
static BASH_INPUT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^<bash-input>((?s:.)*)</bash-input>$"));

fn regex(pattern: &str) -> Regex {
    #[expect(clippy::expect_used, reason = "the patterns are constants")]
    Regex::new(pattern).expect("a valid pattern")
}

/// What discovery reads from a transcript's first and last 64 KB
pub struct Scan {
    /// None when the session has nothing to list: a subagent sidechain, or no
    /// name or prompt
    pub metadata: Option<Metadata>,
    /// The session that the transcript's last whole `continued-in` entry
    /// names
    pub continued_in: Option<String>,
}

pub struct Metadata {
    /// The latest rename, else the AI title, last prompt, summary or first
    /// prompt
    pub name: String,
    pub first_prompt: Option<String>,
    /// The first recorded working directory
    pub cwd: Option<String>,
    /// The first recorded timestamp
    pub created: Option<Timestamp>,
    /// The transcript's last write
    pub modified: Timestamp,
    pub size: u64,
}

pub fn read(transcript: &Path) -> io::Result<Scan> {
    let mut file = File::open(transcript)?;
    let stat = file.metadata()?;
    let size = stat.len();
    let head = read_text(&mut file, 0)?;
    let cut = size > SCAN_BYTES;
    let tail = if cut {
        read_text(&mut file, size - SCAN_BYTES)?
    } else {
        head.clone()
    };
    Ok(Scan {
        metadata: metadata(transcript, &head, &tail, &stat)?,
        continued_in: continued_in(&tail, cut),
    })
}

fn metadata(
    transcript: &Path,
    head: &str,
    tail: &str,
    stat: &fs::Metadata,
) -> io::Result<Option<Metadata>> {
    let first_line = head.split('\n').next().unwrap_or_default();
    if first_line.contains("\"isSidechain\":true") || first_line.contains("\"isSidechain\": true") {
        return Ok(None);
    }

    let first_prompt = first_prompt(head);
    let name = last_string_field(tail, "customTitle")
        .or_else(|| last_string_field(head, "customTitle"))
        .or_else(|| last_string_field(tail, "aiTitle"))
        .or_else(|| last_string_field(head, "aiTitle"))
        .or_else(|| last_string_field(tail, "lastPrompt"))
        .or_else(|| last_string_field(tail, "summary"))
        .or_else(|| first_prompt.clone());
    let Some(name) = name.filter(|name| !name.is_empty()) else {
        return Ok(None);
    };

    let cwd = match first_string_field(head, "cwd") {
        Some(cwd) => Some(cwd),
        None => stream_cwd(transcript)?,
    };
    Ok(Some(Metadata {
        name,
        first_prompt,
        cwd,
        created: first_string_field(head, "timestamp").and_then(|stamp| stamp.parse().ok()),
        modified: Timestamp::try_from(stat.modified()?).unwrap_or_default(),
        size: stat.len(),
    }))
}

/// Up to 64 KB from `start`, as text without a byte order mark
fn read_text(file: &mut File, start: u64) -> io::Result<String> {
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(SCAN_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
}

/// The session that the last whole `continued-in` entry in `tail` names.
/// Resuming a compacted session can move it to a new transcript that repeats
/// the compaction. The old transcript then ends with a `continued-in` entry
/// naming the new session. Only the tail is searched, so a link is missed if
/// the old session ran on long after it.
fn continued_in(tail: &str, cut: bool) -> Option<String> {
    // A cut first line is not JSON
    let lines = if cut {
        tail.split_once('\n').map_or("", |(_, rest)| rest)
    } else {
        tail
    };
    lines
        .rsplit('\n')
        .filter(|line| line.contains("\"type\":\"continued-in\""))
        .find_map(|line| {
            let record = Record::parse(line.as_bytes())?;
            record
                .fields()
                .str("continuedInSessionId")
                .map(str::to_owned)
        })
}

/// The first prompt a person wrote, on one line and cut to 200 characters,
/// else the first slash command's name
fn first_prompt(head: &str) -> Option<String> {
    let mut command: Option<String> = None;
    for line in head.split('\n') {
        let user = line.contains("\"type\":\"user\"") || line.contains("\"type\": \"user\"");
        if !user
            || line.contains("\"tool_result\"")
            || line.contains("\"isMeta\":true")
            || line.contains("\"isMeta\": true")
            || line.contains("\"isCompactSummary\":true")
            || line.contains("\"isCompactSummary\": true")
        {
            continue;
        }
        let Some(record) = Record::parse(line.as_bytes()) else {
            continue;
        };
        let entry = record.fields();
        if entry.str("type") != Some("user") {
            continue;
        }

        for text in user_texts(entry) {
            let unwrapped = PASTED_CONTENT_TAGS.replace_all(text, "");
            let prompt = BASH_INPUT.replace(&unwrapped, "! $1").replace('\n', " ");
            let prompt = prompt.trim();
            if prompt.is_empty() {
                continue;
            }
            if let Some(name) = COMMAND_NAME.captures(prompt).and_then(|found| found.get(1)) {
                command.get_or_insert_with(|| name.as_str().to_owned());
                continue;
            }
            if GENERATED_PROMPT.is_match(prompt) {
                continue;
            }
            let mut chars = prompt.chars();
            let cut: String = chars.by_ref().take(FIRST_PROMPT_LENGTH).collect();
            return Some(if chars.next().is_some() {
                format!("{}…", cut.trim_end())
            } else {
                cut
            });
        }
    }
    command.filter(|command| !command.is_empty())
}

fn user_texts(entry: Fields<'_>) -> Vec<&str> {
    let Some(message) = entry.object("message") else {
        return Vec::new();
    };
    if let Some(content) = message.str("content") {
        return vec![content];
    }
    message
        .objects("content")
        .filter(|block| block.str("type") == Some("text"))
        .filter_map(|block| block.str("text"))
        .collect()
}

/// Every `"key":"value"` string in raw JSONL text, unescaped, in order. A cut
/// line is not JSON, so the scan reads raw text rather than parsing it.
fn string_fields<'t>(text: &'t str, key: &str) -> impl Iterator<Item = Cow<'t, str>> {
    let opening = format!("\"{key}\"");
    let mut from = 0;
    std::iter::from_fn(move || {
        loop {
            let at = from + text.get(from..)?.find(&opening)?;
            let after = at + opening.len();
            match string_value(text.get(after..)?) {
                Some((raw, length)) => {
                    from = after + length;
                    return Some(if raw.contains('\\') {
                        json::unquote(raw).map_or(Cow::Borrowed(raw), Cow::Owned)
                    } else {
                        Cow::Borrowed(raw)
                    });
                }
                None => from = at + 1,
            }
        }
    })
}

/// After a key, `: "value"` with one optional space: the value's raw text and
/// the length of all that was matched
fn string_value(rest: &str) -> Option<(&str, usize)> {
    let rest_after_colon = rest.strip_prefix(':')?;
    let rest_after_space = rest_after_colon
        .strip_prefix(' ')
        .unwrap_or(rest_after_colon);
    let body = rest_after_space.strip_prefix('"')?;
    let start = rest.len() - body.len();
    let mut chars = body.char_indices();
    while let Some((index, char)) = chars.next() {
        match char {
            '"' => return Some((body.get(..index)?, start + index + 1)),
            '\\' => match chars.next() {
                Some((_, '\n' | '\r' | '\u{2028}' | '\u{2029}')) | None => return None,
                Some(_) => {}
            },
            _ => {}
        }
    }
    None
}

fn first_string_field(text: &str, key: &str) -> Option<String> {
    string_fields(text, key)
        .next()
        .filter(|value| !value.is_empty())
        .map(Cow::into_owned)
}

fn last_string_field(text: &str, key: &str) -> Option<String> {
    string_fields(text, key)
        .last()
        .filter(|value| !value.is_empty())
        .map(Cow::into_owned)
}

/// A transcript's first recorded cwd past the head, which a large first prompt
/// can fill
fn stream_cwd(transcript: &Path) -> io::Result<Option<String>> {
    for record in json::records(transcript)? {
        if let Some(cwd) = record?.fields().str("cwd") {
            return Ok(Some(cwd.to_owned()));
        }
    }
    Ok(None)
}
