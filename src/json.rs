//! Stored JSON, read through checked accessors.
//!
//! A store is input that another program writes and changes often. This module
//! turns its bytes into records, and every other module reads them through
//! [`Fields`]. A field with an unexpected JSON type reads as absent, and a
//! `null` reads as absent too.
#![expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "the one module that reads stored JSON with serde_json"
)]

use std::borrow::Cow;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read as _};
use std::path::Path;

use memchr::memmem;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

/// The longest line read. The longest real line is 13 MB.
const LINE_LIMIT: u64 = 64 << 20;
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// The JSON type of a stored value
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Null,
    Bool,
    Number,
    String,
    Array,
    Object,
}

impl Shape {
    fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(_) => Self::Bool,
            Value::Number(_) => Self::Number,
            Value::String(_) => Self::String,
            Value::Array(_) => Self::Array,
            Value::Object(_) => Self::Object,
        }
    }
}

/// One stored record that is a JSON object
pub struct Record(Map<String, Value>);

impl Record {
    /// Parse strict first. On failure, replace invalid UTF-8 and unpaired
    /// surrogate escapes with U+FFFD, and parse once more. None is damage: the
    /// line is not a JSON object.
    pub fn parse(line: &[u8]) -> Option<Self> {
        let value = serde_json::from_slice(line)
            .or_else(|_| serde_json::from_str(&repair(&String::from_utf8_lossy(line))))
            .ok()?;
        match value {
            Value::Object(object) => Some(Self(object)),
            _ => None,
        }
    }

    pub fn fields(&self) -> Fields<'_> {
        Fields(&self.0)
    }
}

/// Checked reads of one stored JSON object
#[derive(Clone, Copy)]
pub struct Fields<'a>(&'a Map<String, Value>);

impl<'a> Fields<'a> {
    /// The JSON type of a field, for a field that may hold more than one
    pub fn shape(self, key: &str) -> Option<Shape> {
        self.0.get(key).map(Shape::of)
    }

    pub fn str(self, key: &str) -> Option<&'a str> {
        match self.0.get(key)? {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn bool(self, key: &str) -> Option<bool> {
        match self.0.get(key)? {
            Value::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    pub fn number(self, key: &str) -> Option<Number> {
        match self.0.get(key)? {
            Value::Number(number) => Some(Number(number.clone())),
            _ => None,
        }
    }

    pub fn object(self, key: &str) -> Option<Self> {
        match self.0.get(key)? {
            Value::Object(object) => Some(Self(object)),
            _ => None,
        }
    }

    /// The objects of an array field, passing over items that are not objects
    pub fn objects(self, key: &str) -> impl Iterator<Item = Self> + use<'a> {
        let items = match self.0.get(key) {
            Some(Value::Array(items)) => items.as_slice(),
            _ => &[],
        };
        items.iter().filter_map(|item| match item {
            Value::Object(object) => Some(Self(object)),
            _ => None,
        })
    }

    /// The items of an array field that holds strings alone
    pub fn strings(self, key: &str) -> Option<Vec<&'a str>> {
        match self.0.get(key)? {
            Value::Array(items) => items
                .iter()
                .map(|item| match item {
                    Value::String(text) => Some(text.as_str()),
                    _ => None,
                })
                .collect(),
            _ => None,
        }
    }

    /// A value of any type, for the reader to print and not inspect
    pub fn json(self, key: &str) -> Option<Json> {
        self.0.get(key).map(|value| Json(value.clone()))
    }

    pub fn keys(self) -> impl Iterator<Item = &'a str> {
        self.0.keys().map(String::as_str)
    }

    /// The whole object, to print
    pub fn to_json(self) -> Json {
        Json(Value::Object(self.0.clone()))
    }

    /// The object without the given fields, to print
    pub fn without(self, keys: &[&str]) -> Json {
        let object = self
            .0
            .iter()
            .filter(|(key, _)| !keys.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        Json(Value::Object(object))
    }
}

/// A stored value the reader passes on without looking inside, such as a tool
/// input
#[derive(Clone, Debug, PartialEq)]
pub struct Json(Value);

impl Json {
    pub fn empty_object() -> Self {
        Self(Value::Object(Map::new()))
    }

    /// The value's fields, when it is an object
    pub fn fields(&self) -> Option<Fields<'_>> {
        match &self.0 {
            Value::Object(object) => Some(Fields(object)),
            _ => None,
        }
    }

    /// Printed as `JSON.stringify(value, null, 2)` prints it
    pub fn pretty(&self) -> String {
        to_pretty(&self.0)
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// A stored number, printed as stored
#[derive(Clone, Debug, PartialEq)]
pub struct Number(serde_json::Number);

impl Number {
    pub fn get(&self) -> f64 {
        self.0.as_f64().unwrap_or(f64::NAN)
    }
}

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// Any value as indented JSON, with two spaces per level
pub fn to_pretty(value: &impl Serialize) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// Text as a JSON string literal, quotes included
pub fn quote(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// The text of a JSON string literal given without its quotes, or None when
/// it is not one
pub fn unquote(inner: &str) -> Option<String> {
    let literal = format!("\"{inner}\"");
    serde_json::from_str(&literal)
        .or_else(|_| serde_json::from_str(&repair(&literal)))
        .ok()
}

// ── Lines ───────────────────────────────────────────────────────────────

/// Each record of a JSONL file, in order. A line that holds no JSON object, or
/// runs past the ceiling, is damage, and reading goes on after it.
pub fn records(path: &Path) -> io::Result<Records> {
    Ok(Records(Lines::new(BufReader::new(File::open(path)?))))
}

pub struct Records(Lines<BufReader<File>>);

impl Iterator for Records {
    type Item = io::Result<Record>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            match self.0.next_line() {
                Ok(Some(line)) => {
                    if let Some(record) = Record::parse(line) {
                        return Some(Ok(record));
                    }
                }
                Ok(None) => return None,
                Err(error) => return Some(Err(error)),
            }
        }
    }
}

/// Lines read through one reused buffer, with a ceiling on their length
struct Lines<R> {
    reader: R,
    line: Vec<u8>,
    at_start: bool,
}

impl<R: BufRead> Lines<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            line: Vec::new(),
            at_start: true,
        }
    }

    /// The next line that is not blank, without its line break
    fn next_line(&mut self) -> io::Result<Option<&[u8]>> {
        let (start, end) = loop {
            self.line.clear();
            let read = (&mut self.reader)
                .take(LINE_LIMIT + 1)
                .read_until(b'\n', &mut self.line)?;
            if read == 0 {
                return Ok(None);
            }
            let at_start = std::mem::take(&mut self.at_start);
            if !self.line.ends_with(b"\n") && read as u64 > LINE_LIMIT {
                self.skip_rest_of_line()?;
                continue;
            }
            // A byte order mark may open the file
            let start = if at_start && self.line.starts_with(BOM) {
                BOM.len()
            } else {
                0
            };
            let mut end = self.line.len();
            for line_break in *b"\n\r" {
                if end > start && self.line.get(end - 1) == Some(&line_break) {
                    end -= 1;
                }
            }
            let line = self.line.get(start..end).unwrap_or_default();
            if !line.iter().all(u8::is_ascii_whitespace) {
                break (start, end);
            }
        };
        Ok(self.line.get(start..end))
    }

    /// Skips to the next line without storing the bytes
    fn skip_rest_of_line(&mut self) -> io::Result<()> {
        loop {
            let buffer = self.reader.fill_buf()?;
            if buffer.is_empty() {
                return Ok(());
            }
            if let Some(end) = memchr::memchr(b'\n', buffer) {
                self.reader.consume(end + 1);
                return Ok(());
            }
            let length = buffer.len();
            self.reader.consume(length);
        }
    }
}

// ── Repair ──────────────────────────────────────────────────────────────

/// Text in which every unpaired surrogate escape reads as the escape for
/// U+FFFD. JavaScript writes such escapes, and `serde_json` rejects them.
fn repair(text: &str) -> Cow<'_, str> {
    let lone = lone_surrogate_escapes(text.as_bytes());
    if lone.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut bytes = text.as_bytes().to_vec();
    for start in lone {
        if let Some(escape) = bytes.get_mut(start..start + 6) {
            escape.copy_from_slice(b"\\ufffd");
        }
    }
    // Only ASCII was replaced, so the text is still UTF-8
    Cow::Owned(String::from_utf8_lossy(&bytes).into_owned())
}

/// Byte offsets of `\uXXXX` escapes that encode half a surrogate pair without
/// the other half
fn lone_surrogate_escapes(bytes: &[u8]) -> Vec<usize> {
    let mut lone = Vec::new();
    let mut paired_low = None;
    for start in memmem::find_iter(bytes, br"\u") {
        if Some(start) == paired_low || !is_escape(bytes, start) {
            continue;
        }
        let Some(unit) = escaped_unit(bytes, start) else {
            continue;
        };
        match unit {
            0xD800..=0xDBFF => {
                let next = start + 6;
                if escaped_unit(bytes, next).is_some_and(|low| (0xDC00..=0xDFFF).contains(&low)) {
                    paired_low = Some(next);
                } else {
                    lone.push(start);
                }
            }
            0xDC00..=0xDFFF => lone.push(start),
            _ => {}
        }
    }
    lone
}

/// Whether the backslash at `at` starts an escape, which holds when an even
/// number of backslashes precede it
fn is_escape(bytes: &[u8], at: usize) -> bool {
    let preceding = bytes
        .get(..at)
        .unwrap_or_default()
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'\\')
        .count();
    preceding % 2 == 0
}

/// The code unit of the `\uXXXX` escape at `at`
fn escaped_unit(bytes: &[u8], at: usize) -> Option<u16> {
    let escape = bytes.get(at..at + 6)?;
    let (prefix, hex) = escape.split_at_checked(2)?;
    if prefix != br"\u" || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
}
