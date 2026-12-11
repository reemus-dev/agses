//! Transcript records decoded into the fields this reader uses.

use std::io;
use std::path::Path;

use crate::json::{self, Fields, Json, Record};

/// Transcript bookkeeping fields left out when a system entry has no content
const ENVELOPE_FIELDS: &[&str] = &[
    "cwd",
    "entrypoint",
    "gitBranch",
    "isMeta",
    "isSidechain",
    "level",
    "logicalParentUuid",
    "parentUuid",
    "sessionId",
    "slug",
    "subtype",
    "timestamp",
    "type",
    "userType",
    "uuid",
    "version",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    User,
    Assistant,
    System,
    Attachment,
    Progress,
    ContinuedIn,
    /// A record type this reader does not read, or none
    #[default]
    Other,
}

impl Kind {
    /// Whether the record links into the `parentUuid` chain
    pub fn is_chain(self) -> bool {
        matches!(
            self,
            Self::User | Self::Assistant | Self::System | Self::Attachment | Self::Progress
        )
    }

    pub fn is_message(self) -> bool {
        matches!(self, Self::User | Self::Assistant)
    }
}

#[derive(Debug, Default)]
pub struct Entry {
    pub kind: Kind,
    pub uuid: Option<String>,
    /// None for a root, an empty `parentUuid` included
    pub parent_uuid: Option<String>,
    pub timestamp: Option<String>,
    pub is_sidechain: bool,
    pub is_meta: bool,
    pub is_compact_summary: bool,
    pub subtype: Option<String>,
    /// Whether a team member wrote the entry
    pub in_team: bool,
    pub agent_id: Option<String>,
    pub source_tool_assistant_uuid: Option<String>,
    pub origin_kind: Option<String>,
    /// `message.id`
    pub message_id: Option<String>,
    /// `message.content`, a string read as one text block
    pub blocks: Vec<Block>,
    /// What a Workflow call's result reports
    pub workflow: Option<WorkflowResult>,
    /// An attachment's type, and the text an outline shows for it
    pub attachment: Option<(Option<String>, String)>,
    /// The user entry a queued command's attachment stands for. A prompt
    /// queued while the agent was busy is recorded only as an attachment.
    pub queued: Option<Box<Entry>>,
    /// A system entry's text
    pub system_text: Option<String>,
    /// The session a `continued-in` entry names
    pub continued_in: Option<String>,
}

#[derive(Debug)]
pub enum Block {
    Text(String),
    /// `tool_use`, or `server_tool_use` when `server`
    ToolUse {
        server: bool,
        id: Option<String>,
        name: Option<String>,
        input: Json,
    },
    ToolResult {
        tool_use_id: Option<String>,
        /// The result's text and images, one per line
        text: String,
        is_error: bool,
    },
    Image,
    /// Any other block. A server tool's result names its call here.
    Other {
        tool_use_id: Option<String>,
        result: Option<ServerResult>,
    },
}

/// A server tool's result, which arrives in the assistant message
#[derive(Debug)]
pub struct ServerResult {
    pub text: String,
    pub is_error: bool,
}

#[derive(Debug, Default)]
pub struct WorkflowResult {
    pub error: Option<String>,
    pub run_id: Option<String>,
    pub task_id: Option<String>,
    pub workflow_name: Option<String>,
    pub summary: Option<String>,
    pub script_path: Option<String>,
}

impl Entry {
    pub fn uuid(&self) -> &str {
        self.uuid.as_deref().unwrap_or_default()
    }

    /// Ids of the entry's `tool_use` calls
    pub fn call_ids(&self) -> impl Iterator<Item = &str> {
        self.blocks.iter().filter_map(|block| match block {
            Block::ToolUse {
                server: false,
                id: Some(id),
                ..
            } => Some(id.as_str()),
            _ => None,
        })
    }

    /// Ids of the calls the entry's tool results answer
    pub fn answered_call_ids(&self) -> impl Iterator<Item = &str> {
        self.blocks.iter().filter_map(|block| match block {
            Block::ToolResult {
                tool_use_id: Some(id),
                ..
            } => Some(id.as_str()),
            _ => None,
        })
    }
}

/// Every entry of a transcript, in file order
pub fn read(transcript: &Path) -> io::Result<Vec<Entry>> {
    json::records(transcript)?
        .map(|record| record.map(|record| decode(&record)))
        .collect()
}

fn decode(record: &Record) -> Entry {
    let fields = record.fields();
    let owned = |key| fields.str(key).map(str::to_owned);
    let flag = |key| fields.bool(key) == Some(true);
    let kind = match fields.str("type") {
        Some("user") => Kind::User,
        Some("assistant") => Kind::Assistant,
        Some("system") => Kind::System,
        Some("attachment") => Kind::Attachment,
        Some("progress") => Kind::Progress,
        Some("continued-in") => Kind::ContinuedIn,
        _ => Kind::Other,
    };
    let mut entry = Entry {
        kind,
        uuid: owned("uuid"),
        parent_uuid: owned("parentUuid").filter(|parent| !parent.is_empty()),
        timestamp: owned("timestamp"),
        is_sidechain: flag("isSidechain"),
        is_meta: flag("isMeta"),
        is_compact_summary: flag("isCompactSummary"),
        subtype: owned("subtype"),
        in_team: fields.str("teamName").is_some_and(|team| !team.is_empty()),
        agent_id: owned("agentId"),
        source_tool_assistant_uuid: owned("sourceToolAssistantUUID"),
        origin_kind: origin_kind(fields.object("origin")),
        ..Entry::default()
    };
    match kind {
        Kind::User | Kind::Assistant => {
            if let Some(message) = fields.object("message") {
                entry.message_id = message.str("id").map(str::to_owned);
                entry.blocks = blocks(message, "content");
            }
            if kind == Kind::User {
                entry.workflow = fields.object("toolUseResult").map(workflow_result);
            }
        }
        Kind::Attachment => {
            let attachment = fields.object("attachment");
            entry.attachment = Some((
                attachment
                    .and_then(|attachment| attachment.str("type"))
                    .map(str::to_owned),
                attachment.map_or_else(|| "{}".to_owned(), attachment_text),
            ));
            entry.queued = attachment.and_then(|attachment| queued(&entry, attachment));
        }
        Kind::System => {
            entry.system_text = Some(
                plain_text(fields, "content")
                    .unwrap_or_else(|| fields.without(ENVELOPE_FIELDS).pretty()),
            );
        }
        Kind::ContinuedIn => entry.continued_in = owned("continuedInSessionId"),
        Kind::Progress | Kind::Other => {}
    }
    entry
}

fn origin_kind(origin: Option<Fields<'_>>) -> Option<String> {
    origin
        .and_then(|origin| origin.str("kind"))
        .map(str::to_owned)
}

/// Content that is a string, read as one text block, or an array of blocks
fn blocks(fields: Fields<'_>, key: &str) -> Vec<Block> {
    if let Some(text) = fields.str(key) {
        return vec![Block::Text(text.to_owned())];
    }
    fields.objects(key).map(block).collect()
}

fn block(block: Fields<'_>) -> Block {
    let owned = |key| block.str(key).map(str::to_owned);
    match block.str("type") {
        Some("text") if block.str("text").is_some() => {
            Block::Text(owned("text").unwrap_or_default())
        }
        Some(kind @ ("tool_use" | "server_tool_use")) => Block::ToolUse {
            server: kind == "server_tool_use",
            id: owned("id"),
            name: owned("name"),
            input: block
                .object("input")
                .map_or_else(Json::empty_object, Fields::to_json),
        },
        Some("tool_result") => Block::ToolResult {
            tool_use_id: owned("tool_use_id"),
            text: content_text(block, "content"),
            is_error: block.bool("is_error") == Some(true),
        },
        Some("image") => Block::Image,
        _ => Block::Other {
            tool_use_id: owned("tool_use_id"),
            result: block.str("tool_use_id").map(|_| server_result(block)),
        },
    }
}

/// A tool result's text and images, one per line
fn content_text(fields: Fields<'_>, key: &str) -> String {
    if let Some(text) = fields.str(key) {
        return text.to_owned();
    }
    let parts: Vec<&str> = fields
        .objects(key)
        .filter_map(|block| match block.str("type") {
            Some("text") => block.str("text"),
            Some("image") => Some("[image]"),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect();
    parts.join("\n")
}

/// The advisor's reply arrives encrypted unless the API returns it in plain
/// text
fn server_result(block: Fields<'_>) -> ServerResult {
    let content = block.object("content");
    let field = |key| {
        content
            .and_then(|content| content.str(key))
            .unwrap_or_default()
            .to_owned()
    };
    match content.and_then(|content| content.str("type")) {
        Some("advisor_result") => ServerResult {
            text: field("text"),
            is_error: false,
        },
        Some("advisor_redacted_result") => ServerResult {
            text: "[encrypted by the server]".to_owned(),
            is_error: false,
        },
        Some("advisor_tool_result_error") => ServerResult {
            text: field("error_code"),
            is_error: true,
        },
        _ => ServerResult {
            text: content_text(block, "content"),
            is_error: false,
        },
    }
}

fn workflow_result(result: Fields<'_>) -> WorkflowResult {
    let owned = |key| result.str(key).map(str::to_owned);
    WorkflowResult {
        error: owned("error"),
        run_id: owned("runId"),
        task_id: owned("taskId"),
        workflow_name: owned("workflowName"),
        summary: owned("summary"),
        script_path: owned("scriptPath"),
    }
}

fn attachment_text(attachment: Fields<'_>) -> String {
    let body = ["content", "text", "stdout"]
        .iter()
        .find_map(|key| plain_text(attachment, key))
        .unwrap_or_else(|| attachment.to_json().pretty());
    match attachment.str("hookName") {
        Some(hook) => format!("{hook}: {body}"),
        None => body,
    }
}

/// A string, or the lines of an array of strings, trimmed and not empty
fn plain_text(fields: Fields<'_>, key: &str) -> Option<String> {
    let text = match fields.strings(key) {
        Some(lines) => lines.join("\n"),
        None => fields.str(key)?.to_owned(),
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn queued(attachment_entry: &Entry, attachment: Fields<'_>) -> Option<Box<Entry>> {
    if attachment.str("type") != Some("queued_command") {
        return None;
    }
    Some(Box::new(Entry {
        kind: Kind::User,
        uuid: Some(attachment.str("source_uuid")?.to_owned()),
        is_sidechain: attachment_entry.is_sidechain,
        is_meta: attachment.bool("isMeta") == Some(true),
        origin_kind: origin_kind(attachment.object("origin")),
        blocks: blocks(attachment, "prompt"),
        ..Entry::default()
    }))
}
