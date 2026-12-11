//! The rows a reader returns, which every command can show.

use jiff::Timestamp;

/// A session as listings show it
#[derive(Clone, Debug)]
pub struct SessionRow {
    /// The harness's own ID
    pub id: String,
    /// The first 14 hex digits of the SHA-256 of `id`
    pub hex_id: String,
    pub project: String,
    pub name: String,
    pub created: Option<Timestamp>,
    pub last_activity: Timestamp,
    /// The transcript's size in bytes
    pub size: u64,
}

impl AsRef<Self> for SessionRow {
    fn as_ref(&self) -> &Self {
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

/// A project's sessions: those listings show, newest first, and those another
/// session continues, which lookups still find
#[derive(Debug)]
pub struct Project<S> {
    /// The directory the sessions ran in
    pub path: String,
    pub sessions: Vec<S>,
    pub continued: Vec<S>,
}

/// What an entry of a thread is, as the flags that select entries see it
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Message(Role),
    Tool,
    Compaction,
    /// An entry that only `--extra` shows
    Extra,
}
