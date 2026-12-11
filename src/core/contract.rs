//! The rows a reader returns, which every command can show.

use std::cmp::Ordering;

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

impl SessionRow {
    /// The order sessions list in: latest activity first, then by ID
    pub fn newest_first(&self, other: &Self) -> Ordering {
        other
            .last_activity
            .cmp(&self.last_activity)
            .then_with(|| self.id.cmp(&other.id))
    }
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

/// What a search looks for in message text
pub struct Query {
    matcher: Matcher,
    /// None matches both roles
    pub role: Option<Role>,
}

enum Matcher {
    /// Lowercased unless the search is case-sensitive
    Literal {
        needle: String,
        case_sensitive: bool,
    },
    Regex(regex::Regex),
}

impl Query {
    /// A substring, matched without case unless `case_sensitive`
    pub fn literal(text: &str, case_sensitive: bool, role: Option<Role>) -> Self {
        let needle = if case_sensitive {
            text.to_owned()
        } else {
            text.to_lowercase()
        };
        Self {
            matcher: Matcher::Literal {
                needle,
                case_sensitive,
            },
            role,
        }
    }

    pub fn regex(
        pattern: &str,
        case_sensitive: bool,
        role: Option<Role>,
    ) -> Result<Self, regex::Error> {
        let regex = regex::RegexBuilder::new(pattern)
            .case_insensitive(!case_sensitive)
            .build()?;
        Ok(Self {
            matcher: Matcher::Regex(regex),
            role,
        })
    }

    pub fn matches(&self, role: Role, text: &str) -> bool {
        if self.role.is_some_and(|wanted| wanted != role) {
            return false;
        }
        match &self.matcher {
            Matcher::Literal {
                needle,
                case_sensitive: true,
            } => text.contains(needle.as_str()),
            Matcher::Literal { needle, .. } => text.to_lowercase().contains(needle.as_str()),
            Matcher::Regex(regex) => regex.is_match(text),
        }
    }
}
