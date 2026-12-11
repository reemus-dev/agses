//! The one write: a session's new name.

use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};

use super::Session;
use crate::json::quote;

/// Append a `custom-title` entry, as `/rename` does. The latest such entry
/// names the session, in a running Claude Code process too. The transcript is
/// opened without create, so one deleted meanwhile fails. A last line without
/// its newline gets one first, so the entry does not join that line.
pub fn rename(session: &Session, name: &str) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .open(&session.transcript)?;
    let mut last = *b"\n";
    if file.metadata()?.len() > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    let line_break = if &last == b"\n" { "" } else { "\n" };
    let entry = format!(
        "{line_break}{{\"type\":\"custom-title\",\"customTitle\":{},\"sessionId\":{}}}\n",
        quote(name),
        quote(&session.row.id)
    );
    file.write_all(entry.as_bytes())
}
