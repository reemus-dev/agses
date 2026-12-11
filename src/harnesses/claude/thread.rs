//! Which entries form a thread, across compactions and continued transcripts.
//!
//! Derived from the Claude Agent SDK for Python
//! (https://github.com/anthropics/claude-agent-sdk-python), adjusted to match
//! what the TypeScript SDK returns for the same transcripts.
//!
//! Copyright (c) 2025 Anthropic, PBC
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy
//! of this software and associated documentation files (the "Software"), to deal
//! in the Software without restriction, including without limitation the rights
//! to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is
//! furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in
//! all copies or substantial portions of the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
//! IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
//! FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
//! AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
//! LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
//! SOFTWARE.

use std::collections::{HashMap, HashSet};
use std::iter;

use indexmap::IndexMap;

use super::entry::{Entry, Kind};

/// Chain entries by uuid. A repeated uuid keeps its first position and its
/// last entry.
type ByUuid<'a> = IndexMap<&'a str, &'a Entry>;

/// The entries of a session's transcripts, oldest transcript first, each up to
/// where the session moved on. A new transcript repeats entries from the
/// compaction it moved at, which keep their place in the old transcript.
pub fn join_continued(transcripts: Vec<(&str, Vec<Entry>)>) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for (id, transcript) in transcripts {
        if let Some(moved) = entries.iter().position(|entry| {
            entry.kind == Kind::ContinuedIn && entry.continued_in.as_deref() == Some(id)
        }) {
            entries.truncate(moved);
        }
        let repeated: HashSet<String> = entries
            .iter()
            .filter_map(|entry| entry.uuid.clone())
            .collect();
        entries.extend(transcript.into_iter().filter(|entry| {
            entry
                .uuid
                .as_ref()
                .is_none_or(|uuid| !repeated.contains(uuid))
        }));
    }
    entries
}

/// A compaction boundary starts a fresh chain (`parentUuid: null`). Re-parent
/// each boundary onto the chain entry written before it, so a thread runs
/// through every compaction in the order it happened.
pub fn relink_compactions(entries: &mut [Entry]) {
    // Kept per sidechain flag, so a main thread skips inline subagent entries
    let mut latest_main: Option<String> = None;
    let mut latest_sidechain: Option<String> = None;
    for entry in entries {
        // A thread walks chain entries alone
        if !entry.kind.is_chain() {
            continue;
        }
        let Some(uuid) = &entry.uuid else { continue };
        let latest = if entry.is_sidechain {
            &mut latest_sidechain
        } else {
            &mut latest_main
        };
        let previous = latest.replace(uuid.clone());
        if entry.subtype.as_deref() == Some("compact_boundary") && entry.parent_uuid.is_none() {
            entry.parent_uuid = previous;
        }
    }
}

/// The main thread: the latest branch's user, assistant and system entries,
/// root first. A queued prompt joins the thread as a user entry under the
/// queued command's own uuid.
pub fn main_thread(entries: &[Entry]) -> Vec<&Entry> {
    conversation_chain(&chain_entries(entries))
        .into_iter()
        .map(as_queued_prompt)
        .filter(|entry| is_main_thread_entry(entry))
        .collect()
}

/// A subagent's thread: its last message back to the root
pub fn subagent_thread(entries: &[Entry]) -> Vec<&Entry> {
    let chain = chain_entries(entries);
    let Some(leaf) = chain.iter().rev().find(|entry| entry.kind.is_message()) else {
        return Vec::new();
    };
    let by_uuid = index_by_uuid(&chain);
    restore_parallel_tool_calls(&by_uuid, walk_back(&by_uuid, leaf))
        .into_iter()
        .map(as_queued_prompt)
        .filter(|entry| entry.kind.is_message())
        .collect()
}

fn chain_entries(entries: &[Entry]) -> Vec<&Entry> {
    entries
        .iter()
        .filter(|entry| entry.kind.is_chain() && entry.uuid.is_some())
        .collect()
}

fn index_by_uuid<'a>(chain: &[&'a Entry]) -> ByUuid<'a> {
    chain.iter().map(|entry| (entry.uuid(), *entry)).collect()
}

fn as_queued_prompt(entry: &Entry) -> &Entry {
    entry.queued.as_deref().unwrap_or(entry)
}

/// Meta entries stay off the thread, except messages from another session
fn is_visible(entry: &Entry) -> bool {
    match entry.kind {
        Kind::System => true,
        Kind::User | Kind::Assistant => {
            !entry.is_meta || entry.origin_kind.as_deref() == Some("peer")
        }
        Kind::Attachment | Kind::Progress | Kind::ContinuedIn | Kind::Other => false,
    }
}

fn is_main_thread_entry(entry: &Entry) -> bool {
    !entry.is_sidechain && !entry.in_team && is_visible(entry)
}

/// The latest main-thread branch, root first. Each terminal entry, one no
/// other entry names as its parent, ends a branch. A branch belongs to the main
/// thread when its nearest non-meta message does. The branch whose terminal
/// comes last in the file wins.
fn conversation_chain<'a>(chain: &[&'a Entry]) -> Vec<&'a Entry> {
    let by_uuid = index_by_uuid(chain);
    let parents: HashSet<&str> = chain
        .iter()
        .filter_map(|entry| entry.parent_uuid.as_deref())
        .collect();
    let on_main = |leaf: &Entry| !leaf.is_sidechain && !leaf.in_team && !leaf.is_meta;
    // The latest branch with a message, if no branch belongs to the main thread
    let mut fallback = None;
    for &terminal in chain.iter().rev() {
        if parents.contains(terminal.uuid()) {
            continue;
        }
        let Some(leaf) = nearest_message(&by_uuid, terminal) else {
            continue;
        };
        if on_main(leaf) {
            return restore_parallel_tool_calls(&by_uuid, walk_back(&by_uuid, terminal));
        }
        fallback.get_or_insert(terminal);
    }
    fallback.map_or_else(Vec::new, |terminal| {
        restore_parallel_tool_calls(&by_uuid, walk_back(&by_uuid, terminal))
    })
}

/// Each entry from `from` up through its parents, stopping at a missing parent
/// or a uuid already seen
fn ancestors<'a>(by_uuid: &ByUuid<'a>, from: &'a Entry) -> impl Iterator<Item = &'a Entry> {
    let mut seen = HashSet::new();
    iter::successors(Some(from), |entry| {
        entry
            .parent_uuid
            .as_deref()
            .and_then(|parent| by_uuid.get(parent).copied())
    })
    .take_while(move |entry| seen.insert(entry.uuid()))
}

/// From `last` back to the root, returned root first
fn walk_back<'a>(by_uuid: &ByUuid<'a>, last: &'a Entry) -> Vec<&'a Entry> {
    let mut chain: Vec<&Entry> = ancestors(by_uuid, last).collect();
    chain.reverse();
    chain
}

/// The branch's nearest non-meta message, else its nearest meta message
fn nearest_message<'a>(by_uuid: &ByUuid<'a>, from: &'a Entry) -> Option<&'a Entry> {
    let mut nearest_meta = None;
    for entry in ancestors(by_uuid, from).filter(|entry| entry.kind.is_message()) {
        if !entry.is_meta {
            return Some(entry);
        }
        nearest_meta = nearest_meta.or(Some(entry));
    }
    nearest_meta
}

// ── Parallel tool calls ─────────────────────────────────────────────────

/// Claude Code writes one assistant entry per content block, chained one after
/// another under a shared `message.id`, and parents each tool result on its
/// own call. A response with parallel tool calls therefore forks, and the walk
/// keeps only the branch the next turn continued from. Put each response's
/// missing calls and results back after its last entry on the chain, calls
/// first, each group in timestamp order.
fn restore_parallel_tool_calls<'a>(by_uuid: &ByUuid<'a>, chain: Vec<&'a Entry>) -> Vec<&'a Entry> {
    // The last on-chain entry of each response
    let mut anchors: IndexMap<&str, &Entry> = IndexMap::new();
    for entry in &chain {
        if let Some(message_id) = assistant_message_id(entry) {
            anchors.insert(message_id, entry);
        }
    }
    if anchors.is_empty() {
        return chain;
    }

    let responses = Responses::index(by_uuid);
    let answered_on_chain: HashSet<&str> = chain
        .iter()
        .flat_map(|&entry| entry.answered_call_ids())
        .collect();
    let mut seen: HashSet<&str> = chain.iter().map(|&entry| entry.uuid()).collect();
    let mut inserts: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for (message_id, anchor) in anchors {
        let recovered =
            responses.missing_from_response(by_uuid, &seen, &answered_on_chain, message_id, anchor);
        if recovered.is_empty() {
            continue;
        }
        seen.extend(recovered.iter().map(|entry| entry.uuid()));
        inserts.insert(anchor.uuid(), recovered);
    }
    if inserts.is_empty() {
        return chain;
    }
    chain
        .into_iter()
        .flat_map(|entry| {
            let recovered = inserts.get(entry.uuid()).cloned().unwrap_or_default();
            iter::once(entry).chain(recovered)
        })
        .collect()
}

struct Responses<'a> {
    /// Every assistant entry of each response, by message id
    siblings: HashMap<&'a str, Vec<&'a Entry>>,
    /// The entry that made each call. None when two responses claim its id.
    call_owner: HashMap<&'a str, Option<&'a Entry>>,
    /// Results under each assistant entry they may belong to: their parent,
    /// their source assistant entry, and the owner of a call they answer, the
    /// last two only from the same writer
    results_by_assistant: HashMap<&'a str, Vec<&'a Entry>>,
}

impl<'a> Responses<'a> {
    fn index(by_uuid: &ByUuid<'a>) -> Self {
        let mut siblings: HashMap<&str, Vec<&Entry>> = HashMap::new();
        let mut call_owner: HashMap<&str, Option<&Entry>> = HashMap::new();
        let mut tool_results = Vec::new();
        for &entry in by_uuid.values() {
            let Some(message_id) = assistant_message_id(entry) else {
                if is_tool_result(entry) {
                    tool_results.push(entry);
                }
                continue;
            };
            siblings.entry(message_id).or_default().push(entry);
            for call_id in entry.call_ids() {
                let same_response = match call_owner.get(call_id) {
                    None => true,
                    Some(None) => false,
                    Some(Some(owner)) => assistant_message_id(owner) == Some(message_id),
                };
                call_owner.insert(call_id, same_response.then_some(entry));
            }
        }

        let mut results_by_assistant: HashMap<&str, Vec<&Entry>> = HashMap::new();
        for result in tool_results {
            let mut file_under = |assistant: &'a str| {
                results_by_assistant
                    .entry(assistant)
                    .or_default()
                    .push(result);
            };
            if let Some(parent) = result.parent_uuid.as_deref() {
                file_under(parent);
            }
            if let Some(source) = result
                .source_tool_assistant_uuid
                .as_deref()
                .and_then(|source| by_uuid.get(source))
                && same_writer(result, source)
            {
                file_under(source.uuid());
            }
            for call_id in result.answered_call_ids() {
                if let Some(Some(owner)) = call_owner.get(call_id)
                    && same_writer(result, owner)
                {
                    file_under(owner.uuid());
                }
            }
        }
        Self {
            siblings,
            call_owner,
            results_by_assistant,
        }
    }

    /// The response's entries and results the walk skipped. A result parented
    /// outside the response counts only when it answers a call still
    /// unanswered.
    fn missing_from_response(
        &self,
        by_uuid: &ByUuid<'a>,
        seen: &HashSet<&str>,
        answered_on_chain: &HashSet<&str>,
        message_id: &str,
        anchor: &'a Entry,
    ) -> Vec<&'a Entry> {
        let group = self
            .siblings
            .get(message_id)
            .map_or_else(|| vec![anchor], Clone::clone);
        let members: HashSet<&str> = group.iter().map(|&entry| entry.uuid()).collect();
        let mut results = Vec::new();
        let mut strays = Vec::new();
        let mut collected = HashSet::new();
        for member in &group {
            for &result in self
                .results_by_assistant
                .get(member.uuid())
                .into_iter()
                .flatten()
            {
                if seen.contains(result.uuid()) || !collected.insert(result.uuid()) {
                    continue;
                }
                if result
                    .parent_uuid
                    .as_deref()
                    .is_some_and(|parent| members.contains(parent))
                {
                    results.push(result);
                } else {
                    strays.push(result);
                }
            }
        }

        let mut answered: HashSet<&str> = results
            .iter()
            .flat_map(|&entry| entry.answered_call_ids())
            .collect();
        strays.sort_by_key(|stray| by_uuid.get_index_of(stray.uuid()));
        for stray in strays {
            let call_ids: Vec<&str> = stray.answered_call_ids().collect();
            let answers_open_call = call_ids.iter().any(|call_id| {
                !answered_on_chain.contains(call_id)
                    && !answered.contains(call_id)
                    && self
                        .call_owner
                        .get(call_id)
                        .copied()
                        .flatten()
                        .is_some_and(|owner| members.contains(owner.uuid()))
            });
            if answers_open_call {
                answered.extend(call_ids);
                results.push(stray);
            }
        }

        let mut missing: Vec<&Entry> = group
            .into_iter()
            .filter(|entry| !seen.contains(entry.uuid()))
            .collect();
        missing.sort_by(|left, right| by_timestamp(left, right));
        results.sort_by(|left, right| by_timestamp(left, right));
        missing.extend(results);
        missing
    }
}

fn assistant_message_id(entry: &Entry) -> Option<&str> {
    if entry.kind != Kind::Assistant {
        return None;
    }
    entry.message_id.as_deref().filter(|id| !id.is_empty())
}

fn is_tool_result(entry: &Entry) -> bool {
    entry.kind == Kind::User
        && entry.parent_uuid.is_some()
        && entry.answered_call_ids().next().is_some()
}

/// Whether two entries were written by the same agent
fn same_writer(left: &Entry, right: &Entry) -> bool {
    left.is_sidechain == right.is_sidechain && left.agent_id == right.agent_id
}

fn by_timestamp(left: &Entry, right: &Entry) -> std::cmp::Ordering {
    let left = left.timestamp.as_deref().unwrap_or_default();
    left.cmp(right.timestamp.as_deref().unwrap_or_default())
}
