//! Message search over a session's threads.

use std::io;

use super::events::{Body, Event};
use super::{Session, Subagent, session_events, subagent_events, subagents};
use crate::core::contract::Query;

/// A thread with at least one message that matched
pub struct Hits {
    /// None for the session's main thread
    pub subagent: Option<Subagent>,
    /// The thread's messages, each with its position among the thread's events
    pub messages: Vec<(usize, Event)>,
    /// Which of `messages` matched, in order
    pub matched: Vec<usize>,
}

/// The session's main thread and, with `children`, its subagents' threads,
/// each where a message matches
pub fn search(session: &Session, query: &Query, children: bool) -> io::Result<Vec<Hits>> {
    let subagents = subagents(session);
    let mut threads = vec![(None, session_events(session, &subagents)?)];
    if children {
        for subagent in &subagents {
            threads.push((
                Some(subagent.clone()),
                subagent_events(&subagents, subagent)?,
            ));
        }
    }
    Ok(threads
        .into_iter()
        .filter_map(|(subagent, events)| hits(subagent, events, query))
        .collect())
}

fn hits(subagent: Option<Subagent>, events: Vec<Event>, query: &Query) -> Option<Hits> {
    let messages: Vec<(usize, Event)> = events
        .into_iter()
        .enumerate()
        .filter(|(_, event)| matches!(event.body, Body::Message { .. }))
        .collect();
    let matched: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(_, (_, event))| match &event.body {
            Body::Message { role, text, .. } => query.matches(*role, text),
            Body::Compaction { .. } | Body::Extra { .. } | Body::Tool(_) => false,
        })
        .map(|(index, _)| index)
        .collect();
    (!matched.is_empty()).then_some(Hits {
        subagent,
        messages,
        matched,
    })
}
