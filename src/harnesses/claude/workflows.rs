//! A session's workflow runs, from its Workflow calls, the runs' journals and
//! their snapshots.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use indexmap::{IndexMap, IndexSet};
use regex::Regex;

use super::events::{Body, Event, Launch};
use super::{Session, Subagent, store};
use crate::json::{self, Fields, Json, Number, Record};

/// Run statuses after which no agent of the run is still working
const SETTLED_STATUSES: &[&str] = &["completed", "failed", "killed"];
const FINISHED_AGENT_STATES: &[&str] = &["cached", "done", "error"];
static NOTICE_STATUS: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(clippy::expect_used, reason = "the pattern is a constant")]
    Regex::new(r"<status>([^<]+)</status>").expect("a valid pattern")
});

pub struct Run {
    pub run_id: String,
    pub name: Option<String>,
    pub summary: Option<String>,
    /// From the run's snapshot when it records the latest launch, else from
    /// that launch's task notification, else `unknown`
    pub status: String,
    pub launches: Vec<RunLaunch>,
    pub script_path: Option<String>,
    /// The snapshot file, written again each time a launch settles
    pub snapshot: Option<PathBuf>,
    pub error: Option<String>,
    /// The script's return value. This and the totals cover the latest launch.
    pub result: Option<Json>,
    pub tokens: Option<Number>,
    pub tool_calls: Option<Number>,
    pub duration: Option<Number>,
    pub phases: Vec<Phase>,
}

pub struct RunLaunch {
    /// The position of the Workflow call among the thread's events
    pub entry: usize,
    pub task_id: String,
    /// The launch's task notification, once it arrived
    pub notice: Option<Notice>,
}

pub struct Notice {
    pub entry: usize,
    pub status: Option<String>,
}

pub struct Phase {
    pub title: Option<String>,
    pub agents: Vec<Agent>,
}

#[derive(Clone)]
pub struct Agent {
    pub id: String,
    pub label: Option<String>,
    pub phase: Option<String>,
    pub model: Option<String>,
    /// The recorded state (`started`, `done`, `error`, …), `cached` for a
    /// result a resume reused, or `stopped` when the run settled first
    pub state: String,
    pub tokens: Option<Number>,
    pub tool_calls: Option<Number>,
    pub duration: Option<Number>,
    pub result: Option<String>,
}

impl Run {
    pub fn agent_count(&self) -> usize {
        self.phases.iter().map(|phase| phase.agents.len()).sum()
    }
}

/// The session's workflow runs in launch order. A run keeps a snapshot,
/// `workflows/<runId>.json`, written when a launch settles, and a journal and
/// agent transcripts under `subagents/workflows/<runId>/`, written as it runs.
/// A resume reuses the run under a new launch, so a snapshot may describe an
/// earlier launch than the latest. A run's files sit under the session that
/// launched it, which may be one this session continues.
pub fn runs(session: &Session, subagents: &[Subagent], events: &[Event]) -> Vec<Run> {
    let mut launches_by_run: IndexMap<String, Vec<RunLaunch>> = IndexMap::new();
    let mut reported_by_run: HashMap<String, &Launch> = HashMap::new();
    // Task id → the run and launch it started
    let mut launches_by_task: HashMap<&str, (String, usize)> = HashMap::new();
    for (entry, event) in events.iter().enumerate() {
        match &event.body {
            Body::Tool(tool) => {
                let Some(launch) = &tool.workflow else {
                    continue;
                };
                let launches = launches_by_run.entry(launch.run_id.clone()).or_default();
                launches_by_task.insert(&launch.task_id, (launch.run_id.clone(), launches.len()));
                launches.push(RunLaunch {
                    entry,
                    task_id: launch.task_id.clone(),
                    notice: None,
                });
                reported_by_run.insert(launch.run_id.clone(), launch);
            }
            Body::Message {
                workflow: Some(launch),
                text,
                ..
            } => {
                let Some((run, index)) = launches_by_task.get(launch.task_id.as_str()) else {
                    continue;
                };
                if let Some(launch) = launches_by_run
                    .get_mut(run)
                    .and_then(|launches| launches.get_mut(*index))
                {
                    let status = NOTICE_STATUS
                        .captures(text)
                        .and_then(|found| found.get(1))
                        .map(|status| status.as_str().to_owned());
                    launch.notice = Some(Notice { entry, status });
                }
            }
            Body::Message { .. } | Body::Compaction { .. } | Body::Extra { .. } => {}
        }
    }

    // Newest first, so a run whose files several sessions hold reads the latest
    let mut run_directories: IndexMap<String, PathBuf> = IndexMap::new();
    for (owner, transcript) in session.transcripts().rev() {
        let Some(folder) = transcript.parent() else {
            continue;
        };
        let directory = folder.join(owner);
        let snapshots = store::entries(&directory.join("workflows")).filter_map(|entry| {
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            let run = name.strip_suffix(".json")?;
            run.starts_with("wf_").then(|| run.to_owned())
        });
        let journals = store::entries(&directory.join("subagents").join("workflows"))
            .filter(|entry| {
                std::fs::symlink_metadata(entry.path().join("journal.jsonl"))
                    .is_ok_and(|journal| journal.is_file())
            })
            .filter_map(|entry| entry.file_name().into_string().ok());
        for run in snapshots.chain(journals) {
            run_directories
                .entry(run)
                .or_insert_with(|| directory.clone());
        }
    }

    let own_directory = session
        .transcript
        .parent()
        .map(|folder| folder.join(&session.row.id))
        .unwrap_or_default();
    let run_ids: IndexSet<String> = launches_by_run
        .keys()
        .chain(run_directories.keys())
        .cloned()
        .collect();
    let mut runs: Vec<Run> = run_ids
        .into_iter()
        .map(|run_id| {
            let directory = run_directories.get(&run_id).unwrap_or(&own_directory);
            let reported = reported_by_run.get(&run_id).copied();
            let launches = launches_by_run.shift_remove(&run_id).unwrap_or_default();
            let agents: Vec<&Subagent> = subagents
                .iter()
                .filter(|subagent| subagent.run_id.as_deref() == Some(run_id.as_str()))
                .collect();
            read_run(directory, run_id, launches, reported, &agents)
        })
        .collect();
    runs.sort_by(|left, right| {
        let first = |run: &Run| {
            run.launches
                .first()
                .map_or(usize::MAX, |launch| launch.entry)
        };
        first(left)
            .cmp(&first(right))
            .then_with(|| left.run_id.cmp(&right.run_id))
    });
    runs
}

fn read_run(
    directory: &Path,
    run_id: String,
    launches: Vec<RunLaunch>,
    reported: Option<&Launch>,
    subagents: &[&Subagent],
) -> Run {
    let snapshot_file = directory.join("workflows").join(format!("{run_id}.json"));
    let snapshot = snapshot_file.is_file().then(|| {
        std::fs::read(&snapshot_file)
            .ok()
            .and_then(|bytes| Record::parse(&bytes))
    });
    let snapshot_fields = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.as_ref().map(Record::fields));
    let journal: Vec<Record> = json::records(
        &directory
            .join("subagents")
            .join("workflows")
            .join(&run_id)
            .join("journal.jsonl"),
    )
    .map(|records| records.filter_map(Result::ok).collect())
    .unwrap_or_default();

    let latest = launches.last();
    let current = snapshot_fields.filter(|snapshot| {
        latest.is_none_or(|latest| snapshot.str("taskId") == Some(latest.task_id.as_str()))
    });
    let current_text = |key| {
        current
            .and_then(|current| current.str(key))
            .map(str::to_owned)
    };
    let status = current_text("status")
        .or_else(|| latest.and_then(|latest| latest.notice.as_ref()?.status.clone()))
        .unwrap_or_else(|| "unknown".to_owned());
    // The Workflow result names the run. The snapshot fills in what it omits.
    let described = |reported: Option<&Option<String>>, key| {
        reported.and_then(Clone::clone).or_else(|| {
            snapshot_fields
                .and_then(|snapshot| snapshot.str(key))
                .map(str::to_owned)
        })
    };
    let progress: Vec<Fields<'_>> = current
        .map(|current| {
            current
                .objects("workflowProgress")
                .filter(|entry| entry.str("type") == Some("workflow_agent"))
                .collect()
        })
        .unwrap_or_default();
    let declared: Vec<Option<String>> = current
        .map(|current| {
            current
                .objects("phases")
                .map(|phase| phase.str("title").map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let settled = SETTLED_STATUSES.contains(&status.as_str());
    let agents = read_agents(&journal, subagents, &progress, settled);
    let number = |key| current.and_then(|current| current.number(key));

    Run {
        name: described(reported.map(|launch| &launch.name), "workflowName"),
        summary: described(reported.map(|launch| &launch.summary), "summary"),
        script_path: described(reported.map(|launch| &launch.script_path), "scriptPath"),
        snapshot: snapshot.is_some().then_some(snapshot_file),
        error: current_text("error"),
        result: current.and_then(|current| current.json("result")),
        tokens: number("totalTokens"),
        tool_calls: number("totalToolCalls"),
        duration: number("durationMs"),
        phases: group_agents(agents, declared),
        run_id,
        status,
        launches,
    }
}

/// Agents across every launch of the run, in the current snapshot's script
/// order, then in start order. The journal records each start and outcome as
/// it happens. The current snapshot adds the latest launch's usage, and marks
/// results a resume reused.
fn read_agents(
    journal: &[Record],
    subagents: &[&Subagent],
    progress: &[Fields<'_>],
    settled: bool,
) -> Vec<Agent> {
    let mut agents: IndexMap<String, Agent> = IndexMap::new();
    let owned = |fields: Fields<'_>, key| fields.str(key).map(str::to_owned);

    for entry in journal.iter().map(Record::fields) {
        let Some(id) = entry.str("agentId").filter(|id| !id.is_empty()) else {
            continue;
        };
        let agent = agent(&mut agents, id);
        match entry.str("type") {
            Some("started") => {
                agent.label = owned(entry, "label");
                agent.phase = owned(entry, "phase");
                "started".clone_into(&mut agent.state);
            }
            Some("result") => {
                "done".clone_into(&mut agent.state);
                agent.result = owned(entry, "result");
            }
            Some("failed") => "error".clone_into(&mut agent.state),
            _ => {}
        }
    }
    for subagent in subagents {
        let agent = agent(&mut agents, &subagent.id);
        if agent.label.is_none() {
            agent.label.clone_from(&subagent.description);
        }
        if agent.phase.is_none() {
            agent.phase.clone_from(&subagent.phase);
        }
    }
    for &entry in progress {
        let Some(id) = entry.str("agentId").filter(|id| !id.is_empty()) else {
            continue;
        };
        let agent = agent(&mut agents, id);
        agent.label = owned(entry, "label").or(agent.label.take());
        agent.phase = owned(entry, "phaseTitle").or(agent.phase.take());
        agent.model = owned(entry, "model");
        if entry.bool("cached") == Some(true) {
            "cached".clone_into(&mut agent.state);
        } else if let Some(state) = entry.str("state") {
            state.clone_into(&mut agent.state);
        }
        agent.tokens = entry.number("tokens");
        agent.tool_calls = entry.number("toolCalls");
        agent.duration = entry.number("durationMs");
        if agent.result.is_none() {
            agent.result = owned(entry, "resultPreview");
        }
    }

    // A killed run leaves its unfinished agents in their last progress state
    if settled {
        for agent in agents.values_mut() {
            if !FINISHED_AGENT_STATES.contains(&agent.state.as_str()) {
                "stopped".clone_into(&mut agent.state);
            }
        }
    }
    let mut positions: IndexMap<Option<&str>, usize> = IndexMap::new();
    for (index, entry) in progress.iter().enumerate() {
        positions.insert(entry.str("agentId"), index);
    }
    let unranked = positions.len();
    let mut agents: Vec<Agent> = agents.into_values().collect();
    agents.sort_by_key(|agent| {
        positions
            .get(&Some(agent.id.as_str()))
            .copied()
            .unwrap_or(unranked)
    });
    agents
}

fn agent<'a>(agents: &'a mut IndexMap<String, Agent>, id: &str) -> &'a mut Agent {
    agents.entry(id.to_owned()).or_insert_with(|| Agent {
        id: id.to_owned(),
        label: None,
        phase: None,
        model: None,
        state: "started".to_owned(),
        tokens: None,
        tool_calls: None,
        duration: None,
        result: None,
    })
}

/// Agents by phase: the script's declared phases first, then any others
fn group_agents(agents: Vec<Agent>, declared: Vec<Option<String>>) -> Vec<Phase> {
    let titles: IndexSet<Option<String>> = declared
        .into_iter()
        .chain(agents.iter().map(|agent| agent.phase.clone()))
        .collect();
    titles
        .into_iter()
        .map(|title| Phase {
            agents: agents
                .iter()
                .filter(|agent| agent.phase == title)
                .cloned()
                .collect(),
            title,
        })
        .collect()
}
