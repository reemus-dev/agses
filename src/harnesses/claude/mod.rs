//! The Claude Code reader: sessions under the config directory, their threads
//! across compactions and continued transcripts, subagents and workflow runs.

mod metadata;
pub mod store;

use std::path::PathBuf;

use crate::core::contract::{self, SessionRow};

pub type Project = contract::Project<Session>;

/// A listed session, with what only Claude Code records
#[derive(Debug)]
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
    /// The transcripts of the sessions this one continues, then its own
    pub fn transcripts(&self) -> Vec<Continued> {
        let mut transcripts = self.continues.clone();
        transcripts.push(Continued {
            id: self.row.id.clone(),
            transcript: self.transcript.clone(),
        });
        transcripts
    }
}
