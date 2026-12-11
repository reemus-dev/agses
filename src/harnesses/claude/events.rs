//! A thread's entries projected into numbered events: messages, compactions,
//! tool calls, and the extra entries that only `--extra` shows.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::Subagent;
use super::entry::{self, Block, Entry, WorkflowResult};
use super::preview::{self, string_argument};
use crate::core::contract::{Kind, Role};
use crate::json::Json;

/// Sender id or name of a subagent hand-back, or a task notification's task id
static SENDER: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(clippy::expect_used, reason = "the pattern is a constant")]
    Regex::new(
        r#"^(?:Another Claude session sent a message:\s*<agent-message from="([^"]+)"|<task-notification>\s*<task-id>([^<]+)</task-id>)"#,
    )
    .expect("a valid pattern")
});

#[derive(Clone, Debug)]
pub struct Event {
    pub uuid: String,
    pub timestamp: Option<String>,
    pub body: Body,
}

#[derive(Clone, Debug)]
pub enum Body {
    Message {
        role: Role,
        text: String,
        /// The subagent that sent this hand-back or task notification
        subagent: Option<String>,
        /// The workflow launch this task notification reports on
        workflow: Option<Launch>,
    },
    /// The summary that continues the thread after a compaction
    Compaction {
        text: String,
    },
    /// An attachment, meta or system entry
    Extra {
        name: String,
        text: String,
    },
    Tool(Tool),
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub name: String,
    pub call_id: String,
    pub input: Json,
    pub result: Option<ToolResult>,
    pub preview: String,
    /// The subagent this call spawned or messaged
    pub subagent: Option<String>,
    /// The workflow run this call launched
    pub workflow: Option<Launch>,
}

#[derive(Clone, Debug)]
pub struct ToolResult {
    pub text: String,
    pub error: bool,
}

/// A Workflow call's launch of a run, as its result reports it. A resumed run
/// keeps its id under a new task.
#[derive(Clone, Debug)]
pub struct Launch {
    pub run_id: String,
    pub task_id: String,
    pub name: Option<String>,
    pub summary: Option<String>,
    pub script_path: Option<String>,
}

impl Body {
    #[deny(clippy::wildcard_enum_match_arm)]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Message { role, .. } => Kind::Message(*role),
            Self::Compaction { .. } => Kind::Compaction,
            Self::Extra { .. } => Kind::Extra,
            Self::Tool(_) => Kind::Tool,
        }
    }

    /// The subagent this event spawned, messaged or heard from
    pub fn subagent(&self) -> Option<&str> {
        match self {
            Self::Message { subagent, .. } => subagent.as_deref(),
            Self::Tool(tool) => tool.subagent.as_deref(),
            Self::Compaction { .. } | Self::Extra { .. } => None,
        }
    }

    /// The workflow launch this event made or reports on
    pub fn workflow(&self) -> Option<&Launch> {
        match self {
            Self::Message { workflow, .. } => workflow.as_ref(),
            Self::Tool(tool) => tool.workflow.as_ref(),
            Self::Compaction { .. } | Self::Extra { .. } => None,
        }
    }

    /// The subagent or workflow run that the event links to
    pub fn link(&self) -> Option<&str> {
        self.subagent()
            .or_else(|| self.workflow().map(|launch| launch.run_id.as_str()))
    }
}

/// Project a thread into events. Claude Code writes one entry per assistant
/// content block, so consecutive text blocks that share an API message id
/// merge into one message. A tool result attaches to its call. Spawning calls,
/// SendMessage calls, and a subagent's hand-backs and notifications all name
/// the subagent. A workflow agent has no spawning call, so only its id links
/// it. Workflow calls and their task notifications name the run launched.
pub fn project(entries: &[Entry], thread: &[&Entry], subagents: &[Subagent]) -> Vec<Event> {
    let (ordered, on_thread) = splice_extras(entries, thread);
    let mut projection = Projection {
        events: Vec::new(),
        on_thread,
        tools_by_call_id: HashMap::new(),
        spawns: subagents
            .iter()
            .filter_map(|subagent| Some((subagent.tool_use_id.clone()?, subagent.id.clone())))
            .collect(),
        subagent_ids: subagents
            .iter()
            .map(|subagent| subagent.id.clone())
            .collect(),
        subagent_names: HashMap::new(),
        launches_by_task_id: HashMap::new(),
        open: None,
    };
    for entry in ordered {
        projection.entry(entry);
    }
    projection.events
}

/// The thread with the entries that hang beneath each thread entry off the
/// thread (hook attachments, plugin and meta messages) spliced in after it.
/// Prompts and replies off the thread belong to abandoned branches, so they and
/// everything beneath them stay out. Every entry of a subagent transcript is a
/// sidechain entry, so only the main thread leaves those out.
fn splice_extras<'a>(
    entries: &'a [Entry],
    thread: &[&'a Entry],
) -> (Vec<&'a Entry>, HashSet<&'a str>) {
    let on_thread: HashSet<&str> = thread.iter().map(|entry| entry.uuid()).collect();
    let sidechain = thread.first().is_some_and(|entry| entry.is_sidechain);
    let mut children: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        let (Some(uuid), Some(parent)) = (&entry.uuid, &entry.parent_uuid) else {
            continue;
        };
        if on_thread.contains(uuid.as_str())
            || entry.is_sidechain != sidechain
            || entry.kind == entry::Kind::Assistant
            || (entry.kind == entry::Kind::User && !entry.is_meta)
        {
            continue;
        }
        children.entry(parent).or_default().push(index);
    }

    let mut ordered = Vec::new();
    // A repeated uuid can make an entry its own descendant
    let mut visited = HashSet::new();
    for &thread_entry in thread {
        ordered.push(thread_entry);
        let mut pending: Vec<usize> = children
            .get(thread_entry.uuid())
            .map(|children| children.iter().rev().copied().collect())
            .unwrap_or_default();
        while let Some(index) = pending.pop() {
            let Some(entry) = entries.get(index) else {
                continue;
            };
            if !visited.insert(index) {
                continue;
            }
            ordered.push(entry);
            if let Some(children) = children.get(entry.uuid()) {
                pending.extend(children.iter().rev());
            }
        }
    }
    (ordered, on_thread)
}

/// Shared state while one thread's entries project into events
struct Projection<'a> {
    events: Vec<Event>,
    on_thread: HashSet<&'a str>,
    tools_by_call_id: HashMap<String, usize>,
    /// Spawning call id → subagent id
    spawns: HashMap<String, String>,
    subagent_ids: HashSet<String>,
    /// SendMessage may address a subagent by the name its spawning call gave
    subagent_names: HashMap<String, String>,
    launches_by_task_id: HashMap<String, Launch>,
    /// The assistant message still taking text blocks from the same API
    /// message
    open: Option<(usize, String)>,
}

impl Projection<'_> {
    #[deny(clippy::wildcard_enum_match_arm)]
    fn entry(&mut self, entry: &Entry) {
        match entry.kind {
            entry::Kind::Attachment => {
                if let Some((name, text)) = &entry.attachment {
                    let name = name.as_deref().unwrap_or("attachment");
                    self.push_extra(entry, name, text.clone());
                }
            }
            entry::Kind::System => {
                let name = entry.subtype.as_deref().unwrap_or("system");
                let text = entry.system_text.clone().unwrap_or_default();
                self.push_extra(entry, name, text);
            }
            entry::Kind::Assistant => self.assistant(entry),
            entry::Kind::User => self.user(entry),
            entry::Kind::Progress | entry::Kind::ContinuedIn | entry::Kind::Other => {}
        }
    }

    fn push(&mut self, entry: &Entry, body: Body) -> usize {
        self.events.push(Event {
            uuid: entry.uuid().to_owned(),
            timestamp: entry.timestamp.clone(),
            body,
        });
        self.events.len() - 1
    }

    fn push_extra(&mut self, entry: &Entry, name: &str, text: String) {
        let name = name.to_owned();
        self.push(entry, Body::Extra { name, text });
    }

    fn resolve_subagent(&self, address: Option<&str>) -> Option<String> {
        let address = address?;
        self.subagent_names.get(address).cloned().or_else(|| {
            self.subagent_ids
                .contains(address)
                .then(|| address.to_owned())
        })
    }

    fn assistant(&mut self, entry: &Entry) {
        let message_id = entry.message_id.as_deref();
        for block in &entry.blocks {
            match block {
                Block::Text(text) => {
                    let text = text.trim();
                    if text.is_empty() {
                        continue;
                    }
                    if let Some((open, open_id)) = &self.open
                        && Some(open_id.as_str()) == message_id
                        && let Some(Event {
                            body:
                                Body::Message {
                                    text: open_text, ..
                                },
                            ..
                        }) = self.events.get_mut(*open)
                    {
                        open_text.push_str("\n\n");
                        open_text.push_str(text);
                        continue;
                    }
                    let index = self.push(
                        entry,
                        Body::Message {
                            role: Role::Assistant,
                            text: text.to_owned(),
                            subagent: None,
                            workflow: None,
                        },
                    );
                    self.open = message_id.map(|id| (index, id.to_owned()));
                }
                Block::ToolUse {
                    id, name, input, ..
                } => {
                    self.tool_call(entry, id.as_deref(), name.as_deref(), input);
                    self.open = None;
                }
                Block::Other {
                    tool_use_id: Some(call_id),
                    result: Some(result),
                } => {
                    // Server tools return their result in the same message
                    if let Some(tool) = self.tool_mut(call_id) {
                        tool.result = Some(ToolResult {
                            text: result.text.clone(),
                            error: result.is_error,
                        });
                    }
                }
                Block::ToolResult { .. } | Block::Image | Block::Other { .. } => {}
            }
        }
    }

    fn tool_mut(&mut self, call_id: &str) -> Option<&mut Tool> {
        let index = *self.tools_by_call_id.get(call_id)?;
        match self.events.get_mut(index) {
            Some(Event {
                body: Body::Tool(tool),
                ..
            }) => Some(tool),
            _ => None,
        }
    }

    fn tool_call(&mut self, entry: &Entry, id: Option<&str>, name: Option<&str>, input: &Json) {
        let name = name.filter(|name| !name.is_empty()).unwrap_or("unknown");
        let call_id = id.unwrap_or_default().to_owned();
        let arguments = input.fields();
        let spawned = self.spawns.get(&call_id).cloned();
        let subagent = spawned.clone().or_else(|| {
            (name == "SendMessage")
                .then(|| arguments.and_then(|input| string_argument(input, &["to"])))
                .flatten()
                .and_then(|address| self.resolve_subagent(Some(address)))
        });
        if let (Some(spawned), Some(alias)) = (
            spawned,
            arguments.and_then(|input| string_argument(input, &["name"])),
        ) {
            self.subagent_names.insert(alias.to_owned(), spawned);
        }
        let tool = Tool {
            name: name.to_owned(),
            preview: arguments.map_or_else(String::new, |input| preview::tool_call(name, input)),
            call_id: call_id.clone(),
            input: input.clone(),
            result: None,
            subagent,
            workflow: None,
        };
        let index = self.push(entry, Body::Tool(tool));
        self.tools_by_call_id.insert(call_id, index);
    }

    fn user(&mut self, entry: &Entry) {
        let mut texts: Vec<&str> = Vec::new();
        for block in &entry.blocks {
            match block {
                Block::ToolResult {
                    tool_use_id,
                    text,
                    is_error,
                } => self.tool_result(
                    entry,
                    tool_use_id.as_deref().unwrap_or_default(),
                    text,
                    *is_error,
                ),
                Block::Text(text) => texts.push(text),
                Block::Image => texts.push("[image]"),
                Block::ToolUse { .. } | Block::Other { .. } => {}
            }
        }
        let text = texts.join("\n");
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if !self.on_thread.contains(entry.uuid()) {
            let name = entry.origin_kind.as_deref().unwrap_or("meta");
            self.push_extra(entry, name, text.to_owned());
            return;
        }
        if is_noise(text) {
            self.push_extra(entry, "meta", text.to_owned());
            return;
        }
        self.open = None;
        if entry.is_compact_summary {
            self.push(
                entry,
                Body::Compaction {
                    text: text.to_owned(),
                },
            );
            return;
        }
        let sender = SENDER.captures(text);
        let address = sender
            .as_ref()
            .and_then(|sender| sender.get(1).or_else(|| sender.get(2)))
            .map(|address| address.as_str());
        let task_id = sender.as_ref().and_then(|sender| sender.get(2));
        let workflow =
            task_id.and_then(|task_id| self.launches_by_task_id.get(task_id.as_str()).cloned());
        let subagent = self.resolve_subagent(address);
        self.push(
            entry,
            Body::Message {
                role: Role::User,
                text: text.to_owned(),
                subagent,
                workflow,
            },
        );
    }

    fn tool_result(&mut self, entry: &Entry, call_id: &str, text: &str, error: bool) {
        let Some(tool) = self.tool_mut(call_id) else {
            return;
        };
        tool.result = Some(ToolResult {
            text: text.to_owned(),
            error,
        });
        if tool.name != "Workflow" {
            return;
        }
        let empty = WorkflowResult::default();
        let reported = entry.workflow.as_ref().unwrap_or(&empty);
        if let Some(launch) = link_workflow_launch(tool, reported) {
            self.launches_by_task_id
                .insert(launch.task_id.clone(), launch);
        }
    }
}

/// Link a Workflow call to the run its result names, titled by the run's name
/// and summary. A script that fails its syntax check still reports a launch,
/// with an error and no run.
fn link_workflow_launch(tool: &mut Tool, reported: &WorkflowResult) -> Option<Launch> {
    if let Some(error) = &reported.error {
        let text = tool
            .result
            .as_ref()
            .map(|result| result.text.clone())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| error.clone());
        tool.result = Some(ToolResult { text, error: true });
        return None;
    }
    let present = |value: &Option<String>| value.clone().filter(|value| !value.is_empty());
    let launch = Launch {
        run_id: present(&reported.run_id)?,
        task_id: present(&reported.task_id)?,
        name: present(&reported.workflow_name),
        summary: present(&reported.summary),
        script_path: present(&reported.script_path),
    };
    let title: Vec<&str> = [&launch.name, &launch.summary]
        .into_iter()
        .filter_map(|part| part.as_deref())
        .collect();
    if !title.is_empty() {
        tool.preview = title.join(": ");
    }
    tool.workflow = Some(launch.clone());
    Some(launch)
}

/// Harness-injected user turns that carry no conversation
fn is_noise(text: &str) -> bool {
    [
        "[Request interrupted by user",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<local-command-caveat>",
        "<command-name>",
    ]
    .iter()
    .any(|start| text.starts_with(start))
        || (text.starts_with("<system-reminder>") && text.ends_with("</system-reminder>"))
}
