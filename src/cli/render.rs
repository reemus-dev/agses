//! How values, sessions and frontmatter print.

use jiff::Timestamp;
use serde::Serialize;

use crate::core::output::truncate;
use crate::harnesses::claude::{Session, Subagent};
use crate::json;

/// One line of `text`, with runs of whitespace as one space, cut to
/// `maximum_width` columns
pub fn preview(text: &str, maximum_width: usize) -> String {
    let line: Vec<&str> = text.split_whitespace().collect();
    truncate(&line.join(" "), maximum_width, false)
}

/// A timestamp in UTC with milliseconds, such as `2026-01-02T06:01:00.000Z`
pub fn iso(timestamp: Timestamp) -> String {
    timestamp.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub fn date(timestamp: Option<Timestamp>) -> String {
    timestamp.map_or_else(
        || "-".to_owned(),
        |timestamp| timestamp.strftime("%Y-%m-%d").to_string(),
    )
}

pub fn date_time(timestamp: Option<Timestamp>) -> String {
    timestamp.map_or_else(
        || "-".to_owned(),
        |timestamp| timestamp.strftime("%Y-%m-%d %H:%M").to_string(),
    )
}

pub fn size(bytes: u64) -> String {
    // Tenths, rounded half up
    let tenths = |unit: u64| (bytes * 10 + unit / 2) / unit;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        let tenths = tenths(1024);
        format!("{}.{} KB", tenths / 10, tenths % 10)
    } else {
        let tenths = tenths(1024 * 1024);
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

/// Milliseconds in their two largest units, such as `4m05s` or `2d03h`
pub fn duration(milliseconds: Option<f64>) -> String {
    let Some(milliseconds) = milliseconds else {
        return "-".to_owned();
    };
    let seconds = (milliseconds / 1000.0 + 0.5).floor();
    if seconds < 60.0 {
        return format!("{seconds}s");
    }
    let minutes = (seconds / 60.0).floor();
    if minutes < 60.0 {
        return format!("{minutes}m{:02}s", seconds % 60.0);
    }
    let hours = (minutes / 60.0).floor();
    if hours < 24.0 {
        return format!("{hours}h{:02}m", minutes % 60.0);
    }
    format!("{}d{:02}h", (hours / 24.0).floor(), hours % 24.0)
}

/// Fields between `---` lines, each value as a JSON string or `null`
pub fn frontmatter(fields: &[(&str, Option<&str>)]) -> String {
    let mut text = String::from("---\n");
    for (name, value) in fields {
        let value = value.map_or_else(|| "null".to_owned(), json::quote);
        text.push_str(&format!("{name}: {value}\n"));
    }
    text.push_str("---");
    text
}

/// The frontmatter that opens a session's output, or a subagent's
pub fn session_frontmatter(session: &Session, subagent: Option<&Subagent>) -> String {
    let row = &session.row;
    let created = row.created.map(iso);
    let transcript = session.transcript.to_string_lossy();
    let mut fields = vec![
        ("hexId", Some(row.hex_id.as_str())),
        ("name", Some(row.name.as_str())),
        ("created", created.as_deref()),
        ("project", Some(row.project.as_str())),
    ];
    let Some(subagent) = subagent else {
        fields.push(("transcript", Some(&transcript)));
        return frontmatter(&fields);
    };
    let subagent_transcript = subagent.transcript.to_string_lossy();
    fields.push(("transcript", Some(&subagent_transcript)));
    fields.extend([
        ("subagent", Some(subagent.id.as_str())),
        ("agentType", subagent.agent_type.as_deref()),
        ("description", subagent.description.as_deref()),
    ]);
    if let Some(run) = &subagent.run_id {
        fields.extend([
            ("workflow", Some(run.as_str())),
            ("phase", subagent.phase.as_deref()),
        ]);
    }
    frontmatter(&fields)
}

/// A session as JSON output shows it
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionJson {
    id: String,
    hex_id: String,
    project: String,
    name: String,
    created: Option<String>,
    last_activity: String,
    size: u64,
    first_prompt: Option<String>,
    transcript: String,
    continues: Vec<ContinuedJson>,
}

#[derive(Serialize)]
struct ContinuedJson {
    id: String,
    transcript: String,
}

impl SessionJson {
    pub fn new(session: &Session) -> Self {
        let row = &session.row;
        Self {
            id: row.id.clone(),
            hex_id: row.hex_id.clone(),
            project: row.project.clone(),
            name: row.name.clone(),
            created: row.created.map(iso),
            last_activity: iso(row.last_activity),
            size: row.size,
            first_prompt: session.first_prompt.clone(),
            transcript: session.transcript.to_string_lossy().into_owned(),
            continues: session
                .continues
                .iter()
                .map(|earlier| ContinuedJson {
                    id: earlier.id.clone(),
                    transcript: earlier.transcript.to_string_lossy().into_owned(),
                })
                .collect(),
        }
    }
}

/// A subagent as JSON output shows it
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentJson {
    id: String,
    agent_type: Option<String>,
    description: Option<String>,
    tool_use_id: Option<String>,
    run_id: Option<String>,
    phase: Option<String>,
    transcript: String,
}

impl SubagentJson {
    pub fn new(subagent: &Subagent) -> Self {
        Self {
            id: subagent.id.clone(),
            agent_type: subagent.agent_type.clone(),
            description: subagent.description.clone(),
            tool_use_id: subagent.tool_use_id.clone(),
            run_id: subagent.run_id.clone(),
            phase: subagent.phase.clone(),
            transcript: subagent.transcript.to_string_lossy().into_owned(),
        }
    }
}
