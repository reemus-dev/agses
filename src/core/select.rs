//! The flags that choose which entries of a thread show.

use std::ops::Range;

use super::contract::{Kind, Role};

/// `--role`, `--no-tools` and `--extra`
pub struct Filter {
    /// None shows both roles
    pub role: Option<Role>,
    pub tools: bool,
    pub extra: bool,
}

impl Filter {
    #[deny(clippy::wildcard_enum_match_arm)]
    pub fn shows(&self, kind: Kind) -> bool {
        match kind {
            Kind::Message(role) => self.role.is_none_or(|shown| shown == role),
            Kind::Compaction => self.role != Some(Role::Assistant),
            Kind::Extra => self.extra,
            Kind::Tool => self.tools && self.role != Some(Role::User),
        }
    }
}

/// The rows that `--first` or `--last` keeps of `count` rows
pub fn window(count: usize, first: Option<usize>, last: Option<usize>) -> Range<usize> {
    let start = last.map_or(0, |last| count.saturating_sub(last));
    let end = first.map_or(count, |first| first.min(count));
    start..end
}
