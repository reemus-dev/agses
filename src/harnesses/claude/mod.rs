//! The Claude Code reader: sessions under the config directory, their threads
//! across compactions and continued transcripts, subagents and workflow runs.

mod entry;
pub mod events;
mod metadata;
pub mod preview;
pub mod rename;
pub mod search;
pub mod store;
mod thread;
pub mod workflows;

use std::path::{Path, PathBuf};
use std::{io, iter};

use events::Event;
use jiff::Timestamp;

use crate::core::contract::{self, SessionRow};
use crate::json;

pub type Project = contract::Project<Session>;

/// A listed session, with what only Claude Code records
#[derive(Clone, Debug)]
pub struct Session {
    pub row: SessionRow,
    pub first_prompt: Option<String>,
    pub transcript: PathBuf,
    /// The sessions this one continues, oldest first, whose transcripts hold
    /// its earlier history
    pub continues: Vec<Continued>,
}

impl AsRef<SessionRow> for Session {
    fn as_ref(&self) -> &SessionRow {
        &self.row
    }
}

#[derive(Clone, Debug)]
pub struct Continued {
    pub id: String,
    pub transcript: PathBuf,
}

/// A subagent's transcript, beside a `.meta.json` naming the Agent call that
/// spawned it or its workflow phase
#[derive(Clone, Debug)]
pub struct Subagent {
    pub id: String,
    pub agent_type: Option<String>,
    pub description: Option<String>,
    /// The Agent tool call that spawned it
    pub tool_use_id: Option<String>,
    /// The workflow run that spawned it, and the run phase it belongs to
    pub run_id: Option<String>,
    pub phase: Option<String>,
    pub transcript: PathBuf,
}

impl Session {
    /// The ID and transcript of each session this one continues, then its own
    pub fn transcripts(&self) -> impl DoubleEndedIterator<Item = (&str, &Path)> {
        self.continues
            .iter()
            .map(|earlier| (earlier.id.as_str(), earlier.transcript.as_path()))
            .chain(iter::once((
                self.row.id.as_str(),
                self.transcript.as_path(),
            )))
    }
}

/// Subagents spawned anywhere in the session or the sessions it continues,
/// nested ones and workflow agents included, in the order they started. Each
/// keeps one transcript across every continuation. Workflow agents live under
/// `workflows/<runId>/`.
pub fn subagents(session: &Session) -> Vec<Subagent> {
    let mut subagents = Vec::new();
    for (owner, transcript) in session.transcripts() {
        let Some(folder) = transcript.parent() else {
            continue;
        };
        let directory = folder.join(owner).join("subagents");
        for (relative, transcript) in agent_transcripts(&directory) {
            let Some(id) = transcript
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("agent-"))
                .and_then(|name| name.strip_suffix(".jsonl"))
            else {
                continue;
            };
            let meta = json::read_object(&transcript.with_extension("meta.json"));
            let field = |key| {
                meta.as_ref()
                    .and_then(|meta| meta.fields().str(key))
                    .map(str::to_owned)
            };
            let run_id = match relative.as_slice() {
                [workflows, run, ..] if workflows == "workflows" => Some(run.clone()),
                _ => None,
            };
            subagents.push(Subagent {
                id: id.to_owned(),
                agent_type: field("agentType"),
                description: field("description"),
                tool_use_id: field("toolUseId"),
                run_id,
                phase: field("workflowPhase"),
                transcript,
            });
        }
    }
    subagents.sort_by_cached_key(|subagent| {
        let started = started(&subagent.transcript);
        (started.is_none(), started, subagent.id.clone())
    });
    subagents
}

/// The transcript's first recorded time. A fork that copies its parent's
/// thread takes that thread's first time, so such forks of one parent tie.
fn started(transcript: &Path) -> Option<Timestamp> {
    json::records(transcript)
        .ok()?
        .map_while(Result::ok)
        .find_map(|record| record.fields().str("timestamp")?.parse().ok())
}

/// Each `agent-*.jsonl` below `directory`, with the directories that lead to
/// it
fn agent_transcripts(directory: &Path) -> Vec<(Vec<String>, PathBuf)> {
    let mut found = Vec::new();
    let mut pending = vec![(Vec::new(), directory.to_path_buf())];
    while let Some((relative, directory)) = pending.pop() {
        for entry in store::entries(&directory) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                let mut nested = relative.clone();
                nested.push(name);
                pending.push((nested, entry.path()));
            } else if entry.file_type().is_ok_and(|kind| kind.is_file())
                && name.starts_with("agent-")
                && name.ends_with(".jsonl")
            {
                found.push((relative.clone(), entry.path()));
            }
        }
    }
    found
}

/// Every event on the session's main thread, across compactions and the
/// transcripts it continues
pub fn session_events(session: &Session, subagents: &[Subagent]) -> io::Result<Vec<Event>> {
    let mut transcripts = Vec::new();
    for (id, transcript) in session.transcripts() {
        transcripts.push((id, entry::read(transcript)?));
    }
    let mut entries = thread::join_continued(transcripts);
    thread::relink_compactions(&mut entries);
    let thread = thread::main_thread(&entries);
    Ok(events::project(&entries, &thread, subagents))
}

/// Every event on a subagent's thread, across compactions. A fork's transcript
/// opens with a copy of its parent's thread, so the thread starts at the
/// Agent call that spawned it.
pub fn subagent_events(subagents: &[Subagent], subagent: &Subagent) -> io::Result<Vec<Event>> {
    let mut entries = entry::read(&subagent.transcript)?;
    thread::relink_compactions(&mut entries);
    let thread = thread::subagent_thread(&entries);
    let start = subagent.tool_use_id.as_deref().and_then(|call_id| {
        thread.iter().position(|entry| {
            entry.kind == entry::Kind::Assistant
                && entry.blocks.iter().any(|block| {
                    matches!(block, entry::Block::ToolUse { id: Some(id), .. } if id == call_id)
                })
        })
    });
    let thread = thread.get(start.unwrap_or(0)..).unwrap_or_default();
    Ok(events::project(&entries, thread, subagents))
}
