//! How an event prints: as a block of text, in full, as JSON, or as an outline
//! row. An event's number is its 1-based position in the thread.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::render::preview;
use crate::core::contract::Role;
use crate::harnesses::claude::events::{Body, Event, Launch, Tool, ToolResult};
use crate::json::Json;

/// `mcp__server__tool` reads as `server:tool` in the label column
static MCP_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(clippy::expect_used, reason = "the pattern is a constant")]
    Regex::new(r"^mcp__([^\n\r\x{2028}\x{2029}]+?)__").expect("a valid pattern")
});

const MAXIMUM_LABEL_WIDTH: usize = 32;

fn role_name(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
    }
}

pub fn label(body: &Body) -> &str {
    match body {
        Body::Message { role, .. } => role_name(*role),
        Body::Compaction { .. } => "compaction",
        Body::Extra { name, .. } | Body::Tool(Tool { name, .. }) => name,
    }
}

fn row_label(body: &Body) -> String {
    MCP_PREFIX.replace(label(body), "$1:").into_owned()
}

fn failed(tool: &Tool) -> bool {
    tool.result.as_ref().is_some_and(|result| result.error)
}

// ── Text ────────────────────────────────────────────────────────────────

/// Attributes as `name="value"`, leaving out those without a value
fn attributes(pairs: &[(&str, Option<&str>)]) -> String {
    let pairs: Vec<String> = pairs
        .iter()
        .filter_map(|(name, value)| {
            let escaped = (*value)?
                .replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            Some(format!("{name}=\"{escaped}\""))
        })
        .collect();
    pairs.join(" ")
}

fn block(tag: &str, attributes: &str, text: &str) -> String {
    format!("<{tag} {attributes}>\n{text}\n</{tag}>")
}

/// A message as a block, marked when a search matched it
pub fn message(number: usize, event: &Event, matched: bool) -> String {
    let Body::Message { role, text, .. } = &event.body else {
        return String::new();
    };
    let number = number.to_string();
    let attributes = attributes(&[
        ("entry", Some(&number)),
        ("time", event.timestamp.as_deref()),
        ("subagent", event.body.subagent()),
        (
            "workflow",
            event.body.workflow().map(|launch| launch.run_id.as_str()),
        ),
        ("match", matched.then_some("true")),
    ]);
    block(role_name(*role), &attributes, text)
}

/// An event as `read` shows it in a thread
pub fn compact(number: usize, event: &Event) -> String {
    let number_text = number.to_string();
    let time = event.timestamp.as_deref();
    match &event.body {
        Body::Message { .. } => message(number, event, false),
        Body::Compaction { text } => block(
            "compaction",
            &attributes(&[("entry", Some(&number_text)), ("time", time)]),
            text,
        ),
        Body::Extra { name, text } => block(
            "extra",
            &attributes(&[
                ("entry", Some(&number_text)),
                ("time", time),
                ("name", Some(name)),
            ]),
            text,
        ),
        Body::Tool(tool) => format!(
            "<tool {}>{}</tool>",
            tool_attributes(&number_text, event, tool, false),
            tool.preview
        ),
    }
}

/// An event in full, with a tool call's input and result
pub fn detail(number: usize, event: &Event) -> String {
    let Body::Tool(tool) = &event.body else {
        return compact(number, event);
    };
    let result = match &tool.result {
        None => "(no result recorded)",
        Some(result) if result.text.is_empty() => "(empty)",
        Some(result) => &result.text,
    };
    [
        format!(
            "<tool {}>",
            tool_attributes(&number.to_string(), event, tool, true)
        ),
        "<input>".to_owned(),
        tool.input.pretty(),
        "</input>".to_owned(),
        "<result>".to_owned(),
        result.to_owned(),
        "</result>".to_owned(),
        "</tool>".to_owned(),
    ]
    .join("\n")
}

fn tool_attributes(number: &str, event: &Event, tool: &Tool, call_id: bool) -> String {
    attributes(&[
        ("entry", Some(number)),
        ("time", event.timestamp.as_deref()),
        ("name", Some(&tool.name)),
        ("callId", call_id.then_some(tool.call_id.as_str())),
        ("subagent", tool.subagent.as_deref()),
        (
            "workflow",
            tool.workflow.as_ref().map(|launch| launch.run_id.as_str()),
        ),
        ("error", failed(tool).then_some("true")),
    ])
}

/// The outline's rows, each cut to `width` columns. Label and prefix lengths
/// count UTF-16 units, as 0.3 laid them out.
pub fn outline_rows(numbered: &[(usize, &Event)], width: usize) -> Vec<String> {
    let units = |text: &str| text.encode_utf16().count();
    let label_width = numbered
        .iter()
        .map(|(_, event)| units(&row_label(&event.body)))
        .max()
        .unwrap_or(0)
        .clamp(1, MAXIMUM_LABEL_WIDTH);
    let number_width = numbered
        .last()
        .map_or(0, |(number, _)| *number)
        .to_string()
        .len()
        + 1;
    numbered
        .iter()
        .map(|(number, event)| {
            let link = event
                .body
                .link()
                .map(|link| format!("@{link} "))
                .unwrap_or_default();
            let mut label = preview(&row_label(&event.body), label_width);
            let padding = label_width.saturating_sub(units(&label));
            label.extend(std::iter::repeat_n(' ', padding));
            let prefix = format!("{:<number_width$} {label} {link}", format!("#{number}"));
            let text = match &event.body {
                Body::Tool(tool) if failed(tool) => format!("{} [error]", tool.preview),
                Body::Tool(tool) => tool.preview.clone(),
                Body::Message { text, .. }
                | Body::Compaction { text }
                | Body::Extra { text, .. } => text.clone(),
            };
            let room = width.saturating_sub(units(&prefix)).max(1);
            format!("{prefix}{}", preview(&text, room))
                .trim_end()
                .to_owned()
        })
        .collect()
}

// ── JSON ────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchJson<'a> {
    run_id: &'a str,
    task_id: &'a str,
    name: Option<&'a str>,
    summary: Option<&'a str>,
    script_path: Option<&'a str>,
}

impl<'a> LaunchJson<'a> {
    pub fn new(launch: &'a Launch) -> Self {
        Self {
            run_id: &launch.run_id,
            task_id: &launch.task_id,
            name: launch.name.as_deref(),
            summary: launch.summary.as_deref(),
            script_path: launch.script_path.as_deref(),
        }
    }
}

#[derive(Serialize)]
pub struct ResultJson<'a> {
    text: &'a str,
    error: bool,
}

/// An event in full, as JSON
#[derive(Serialize)]
#[serde(untagged)]
pub enum EventJson<'a> {
    Message {
        #[serde(rename = "ref")]
        number: usize,
        kind: &'static str,
        role: &'static str,
        text: &'a str,
        uuid: &'a str,
        timestamp: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        subagent: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        workflow: Option<LaunchJson<'a>>,
    },
    Text {
        #[serde(rename = "ref")]
        number: usize,
        kind: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<&'a str>,
        text: &'a str,
        uuid: &'a str,
        timestamp: Option<&'a str>,
    },
    Tool {
        #[serde(rename = "ref")]
        number: usize,
        kind: &'static str,
        name: &'a str,
        preview: &'a str,
        #[serde(rename = "callId")]
        call_id: &'a str,
        input: &'a Json,
        result: Option<ResultJson<'a>>,
        uuid: &'a str,
        timestamp: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        subagent: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        workflow: Option<LaunchJson<'a>>,
    },
}

impl<'a> EventJson<'a> {
    pub fn new(number: usize, event: &'a Event) -> Self {
        let uuid = event.uuid.as_str();
        let timestamp = event.timestamp.as_deref();
        match &event.body {
            Body::Message {
                role,
                text,
                subagent,
                workflow,
            } => Self::Message {
                number,
                kind: "message",
                role: role_name(*role),
                text,
                uuid,
                timestamp,
                subagent: subagent.as_deref(),
                workflow: workflow.as_ref().map(LaunchJson::new),
            },
            Body::Compaction { text } => Self::Text {
                number,
                kind: "compaction",
                name: None,
                text,
                uuid,
                timestamp,
            },
            Body::Extra { name, text } => Self::Text {
                number,
                kind: "extra",
                name: Some(name),
                text,
                uuid,
                timestamp,
            },
            Body::Tool(tool) => Self::Tool {
                number,
                kind: "tool",
                name: &tool.name,
                preview: &tool.preview,
                call_id: &tool.call_id,
                input: &tool.input,
                result: tool
                    .result
                    .as_ref()
                    .map(|ToolResult { text, error }| ResultJson {
                        text,
                        error: *error,
                    }),
                uuid,
                timestamp,
                subagent: tool.subagent.as_deref(),
                workflow: tool.workflow.as_ref().map(LaunchJson::new),
            },
        }
    }
}

/// An outline row, as JSON
#[derive(Serialize)]
pub struct RowJson<'a> {
    #[serde(rename = "ref")]
    number: usize,
    kind: &'static str,
    label: &'a str,
    timestamp: Option<&'a str>,
    preview: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subagent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workflow: Option<LaunchJson<'a>>,
}

impl<'a> RowJson<'a> {
    pub fn new(number: usize, event: &'a Event) -> Self {
        let (kind, preview_text, error) = match &event.body {
            Body::Message { text, .. } => ("message", preview(text, 200), None),
            Body::Compaction { text } => ("compaction", preview(text, 200), None),
            Body::Extra { text, .. } => ("extra", preview(text, 200), None),
            Body::Tool(tool) => ("tool", tool.preview.clone(), Some(failed(tool))),
        };
        Self {
            number,
            kind,
            label: label(&event.body),
            timestamp: event.timestamp.as_deref(),
            preview: preview_text,
            error,
            subagent: event.body.subagent(),
            workflow: event.body.workflow().map(LaunchJson::new),
        }
    }
}
