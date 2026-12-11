//! The one write: a session's new name.

use std::fs::OpenOptions;
use std::io::{self, Write};

use super::Session;
use crate::json::quote;

/// Append a `custom-title` entry, as `/rename` does. The latest such entry
/// names the session, in a running Claude Code process too. The transcript is
/// opened without create, so one deleted meanwhile fails.
pub fn rename(session: &Session, name: &str) -> io::Result<()> {
    let entry = format!(
        "{{\"type\":\"custom-title\",\"customTitle\":{},\"sessionId\":{}}}\n",
        quote(name),
        quote(&session.row.id)
    );
    OpenOptions::new()
        .append(true)
        .open(&session.transcript)?
        .write_all(entry.as_bytes())
}
