use std::io::Write;

use clap::Args;
use serde::Serialize;

use super::render::{SessionJson, duration, frontmatter, preview, session_frontmatter};
use super::thread::{resolve_session, unreadable};
use super::{Failure, FormatArg, Target};
use crate::core::output::{output_width, print_json, table};
use crate::harnesses::claude::events::Event;
use crate::harnesses::claude::preview::shorten_path;
use crate::harnesses::claude::workflows::{self, Agent, Phase, Run, RunLaunch};
use crate::harnesses::claude::{self, Session};
use crate::json::{Json, Number};

#[derive(Args)]
pub struct Arguments {
    #[command(flatten)]
    target: Target,
    /// Show this run's agents (run id, prefix, or linked entry ref)
    #[arg(long, short = 'r', value_name = "id|ref", allow_hyphen_values = true)]
    run: Option<String>,
    #[command(flatten)]
    format: FormatArg,
}

pub fn run(arguments: &Arguments, out: &mut impl Write) -> Result<(), Failure> {
    let session = resolve_session(&arguments.target)?;
    let subagents = claude::subagents(&session);
    let events = claude::session_events(&session, &subagents).map_err(unreadable)?;
    let runs = workflows::runs(&session, &subagents, &events);

    if let Some(query) = &arguments.run {
        let run = find_run(&runs, &events, query)?;
        if arguments.format.json() {
            #[derive(Serialize)]
            struct Output<'a> {
                session: SessionJson,
                run: RunJson<'a>,
            }
            let output = Output {
                session: SessionJson::new(&session),
                run: RunJson::new(run, true),
            };
            print_json(out, &output)?;
            return Ok(());
        }
        writeln!(out, "{}", format_run(&session, run))?;
        return Ok(());
    }

    if arguments.format.json() {
        #[derive(Serialize)]
        struct Output<'a> {
            session: SessionJson,
            runs: Vec<RunJson<'a>>,
        }
        let output = Output {
            session: SessionJson::new(&session),
            runs: runs.iter().map(|run| RunJson::new(run, false)).collect(),
        };
        print_json(out, &output)?;
        return Ok(());
    }
    writeln!(out, "{}", format_runs(&session, &runs))?;
    Ok(())
}

/// The run `query` names: the number of a launch or its task notification,
/// else an exact run id, else a unique run id prefix, `wf_` optional. An
/// all-digit query is always a number.
fn find_run<'a>(runs: &'a [Run], events: &[Event], query: &str) -> Result<&'a Run, Failure> {
    if !query.is_empty() && query.bytes().all(|byte| byte.is_ascii_digit()) {
        let number = query.trim_start_matches('0');
        let number = if number.is_empty() { "0" } else { number };
        let event = number
            .parse::<usize>()
            .ok()
            .and_then(|number| events.get(number.checked_sub(1)?))
            .ok_or_else(|| Failure::new(format!("Session entry #{number} does not exist.")))?;
        let run_id = event.body.workflow().map(|launch| launch.run_id.as_str());
        return runs
            .iter()
            .find(|run| Some(run.run_id.as_str()) == run_id)
            .ok_or_else(|| {
                Failure::new(format!(
                    "Session entry #{number} does not name a workflow run."
                ))
            });
    }

    let needle = query.to_lowercase();
    if let Some(exact) = runs.iter().find(|run| run.run_id == needle) {
        return Ok(exact);
    }
    let prefix = if needle.starts_with("wf_") {
        needle
    } else {
        format!("wf_{needle}")
    };
    let matches: Vec<&Run> = runs
        .iter()
        .filter(|run| run.run_id.starts_with(&prefix))
        .collect();
    match matches.as_slice() {
        [] => Err(Failure::new(format!(
            "Unknown workflow run \"{query}\" in this session."
        ))),
        [only] => Ok(only),
        _ => {
            let lines: Vec<String> = matches
                .iter()
                .map(|run| {
                    format!(
                        "  {}  {}",
                        run.run_id,
                        run.name.as_deref().unwrap_or_default()
                    )
                })
                .collect();
            Err(Failure::new(format!(
                "Ambiguous workflow run prefix \"{query}\". Matches:\n{}",
                lines.join("\n")
            )))
        }
    }
}

// ── Text ────────────────────────────────────────────────────────────────

fn tokens(tokens: Option<&Number>) -> String {
    let Some(tokens) = tokens.map(Number::get) else {
        return "-".to_owned();
    };
    if tokens < 1000.0 {
        return number(tokens);
    }
    // Rounded half up, as the integer counts that Claude Code writes allow
    if tokens < 1_000_000.0 {
        return format!("{}k", (tokens / 1000.0 + 0.5).floor());
    }
    let hundredths = (tokens / 10_000.0 + 0.5).floor();
    format!("{:.2}M", hundredths / 100.0)
}

/// A number as JavaScript prints it, for the numbers Claude Code writes
fn number(value: f64) -> String {
    format!("{value}")
}

fn launch_numbers(run: &Run) -> String {
    let numbers: Vec<String> = run
        .launches
        .iter()
        .map(|launch| format!("#{}", launch.entry + 1))
        .collect();
    if numbers.is_empty() {
        "-".to_owned()
    } else {
        numbers.join(", ")
    }
}

fn format_runs(session: &Session, runs: &[Run]) -> String {
    let frontmatter = session_frontmatter(session, None);
    if runs.is_empty() {
        return format!("{frontmatter}\n\nNo workflow runs in this session.");
    }
    let headers = [
        "Launch", "Run", "Name", "Status", "Agents", "Tokens", "Duration",
    ];
    let rows: Vec<Vec<String>> = runs
        .iter()
        .map(|run| {
            vec![
                launch_numbers(run),
                run.run_id.clone(),
                run.name.clone().unwrap_or_else(|| "-".to_owned()),
                run.status.clone(),
                run.agent_count().to_string(),
                tokens(run.tokens.as_ref()),
                duration(run.duration.as_ref().map(Number::get)),
            ]
        })
        .collect();
    format!(
        "{frontmatter}\n\n{}",
        table(&headers, &rows, &[2], output_width())
    )
}

fn format_run(session: &Session, run: &Run) -> String {
    // Key run fields lead, and long values trail so short ones stay scannable
    let error = run
        .error
        .as_deref()
        .map(|error| error.split('\n').next().unwrap_or_default());
    let launches = (!run.launches.is_empty()).then(|| launch_numbers(run));
    let run_tokens = run.tokens.as_ref().map(|count| tokens(Some(count)));
    let run_duration = run
        .duration
        .as_ref()
        .map(|count| duration(Some(count.get())));
    let script = run.script_path.as_deref().map(shorten_path);
    let snapshot = run
        .snapshot
        .as_ref()
        .map(|path| shorten_path(&path.to_string_lossy()));
    let frontmatter = frontmatter(&[
        ("run", Some(&run.run_id)),
        ("name", run.name.as_deref()),
        ("status", Some(&run.status)),
        ("error", error),
        ("launches", launches.as_deref()),
        ("tokens", run_tokens.as_deref()),
        ("duration", run_duration.as_deref()),
        ("hexId", Some(&session.row.hex_id)),
        ("sessionName", Some(&session.row.name)),
        ("project", Some(&session.row.project)),
        ("summary", run.summary.as_deref()),
        ("script", script.as_deref()),
        ("snapshot", snapshot.as_deref()),
    ]);
    let headers = [
        "Phase", "Agent", "Label", "Model", "State", "Tokens", "Tools", "Duration", "Result",
    ];
    let rows: Vec<Vec<String>> = run
        .phases
        .iter()
        .flat_map(|phase| {
            let title = phase.title.clone().unwrap_or_else(|| "-".to_owned());
            if phase.agents.is_empty() {
                return vec![vec![title, "-".to_owned()]];
            }
            phase
                .agents
                .iter()
                .enumerate()
                .map(|(index, agent)| {
                    vec![
                        if index == 0 {
                            title.clone()
                        } else {
                            String::new()
                        },
                        format!("@{}", agent.id),
                        agent.label.clone().unwrap_or_else(|| "-".to_owned()),
                        agent.model.clone().unwrap_or_else(|| "-".to_owned()),
                        agent.state.clone(),
                        tokens(agent.tokens.as_ref()),
                        agent
                            .tool_calls
                            .as_ref()
                            .map_or_else(|| "-".to_owned(), |count| number(count.get())),
                        duration(agent.duration.as_ref().map(Number::get)),
                        preview(agent.result.as_deref().unwrap_or("-"), 200),
                    ]
                })
                .collect()
        })
        .collect();
    let table = if rows.is_empty() {
        "No agents recorded.".to_owned()
    } else {
        table(&headers, &rows, &[8, 2], output_width())
    };
    format!("{frontmatter}\n\n{table}")
}

// ── JSON ────────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RunJson<'a> {
    run_id: &'a str,
    name: Option<&'a str>,
    summary: Option<&'a str>,
    status: &'a str,
    launches: Vec<LaunchJson<'a>>,
    script_path: Option<&'a str>,
    snapshot: Option<String>,
    error: Option<&'a str>,
    /// With the run's phases alone
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Option<&'a Json>>,
    tokens: Option<&'a Number>,
    tool_calls: Option<&'a Number>,
    duration: Option<&'a Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    phases: Option<Vec<PhaseJson<'a>>>,
    /// Without the phases, how many agents they hold
    #[serde(skip_serializing_if = "Option::is_none")]
    agents: Option<usize>,
}

impl<'a> RunJson<'a> {
    fn new(run: &'a Run, phases: bool) -> Self {
        Self {
            run_id: &run.run_id,
            name: run.name.as_deref(),
            summary: run.summary.as_deref(),
            status: &run.status,
            launches: run.launches.iter().map(LaunchJson::new).collect(),
            script_path: run.script_path.as_deref(),
            snapshot: run
                .snapshot
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            error: run.error.as_deref(),
            result: phases.then_some(run.result.as_ref()),
            tokens: run.tokens.as_ref(),
            tool_calls: run.tool_calls.as_ref(),
            duration: run.duration.as_ref(),
            phases: phases.then(|| run.phases.iter().map(PhaseJson::new).collect()),
            agents: (!phases).then(|| run.agent_count()),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LaunchJson<'a> {
    #[serde(rename = "ref")]
    number: usize,
    task_id: &'a str,
    notice: Option<NoticeJson<'a>>,
}

#[derive(Serialize)]
struct NoticeJson<'a> {
    #[serde(rename = "ref")]
    number: usize,
    status: Option<&'a str>,
}

impl<'a> LaunchJson<'a> {
    fn new(launch: &'a RunLaunch) -> Self {
        Self {
            number: launch.entry + 1,
            task_id: &launch.task_id,
            notice: launch.notice.as_ref().map(|notice| NoticeJson {
                number: notice.entry + 1,
                status: notice.status.as_deref(),
            }),
        }
    }
}

#[derive(Serialize)]
struct PhaseJson<'a> {
    title: Option<&'a str>,
    agents: Vec<AgentJson<'a>>,
}

impl<'a> PhaseJson<'a> {
    fn new(phase: &'a Phase) -> Self {
        Self {
            title: phase.title.as_deref(),
            agents: phase.agents.iter().map(AgentJson::new).collect(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentJson<'a> {
    id: &'a str,
    label: Option<&'a str>,
    phase: Option<&'a str>,
    model: Option<&'a str>,
    state: &'a str,
    tokens: Option<&'a Number>,
    tool_calls: Option<&'a Number>,
    duration: Option<&'a Number>,
    result: Option<&'a str>,
}

impl<'a> AgentJson<'a> {
    fn new(agent: &'a Agent) -> Self {
        Self {
            id: &agent.id,
            label: agent.label.as_deref(),
            phase: agent.phase.as_deref(),
            model: agent.model.as_deref(),
            state: &agent.state,
            tokens: agent.tokens.as_ref(),
            tool_calls: agent.tool_calls.as_ref(),
            duration: agent.duration.as_ref(),
            result: agent.result.as_deref(),
        }
    }
}
