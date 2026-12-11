use std::io::Write;

use clap::Args;
use serde::Serialize;

use super::event::{EventJson, message};
use super::read::RoleArg;
use super::render::{SessionJson, SubagentJson, session_frontmatter};
use super::{Failure, FormatArg, MAX_SAFE_INTEGER, ProjectArg};
use crate::core::contract::Query;
use crate::core::resolve;
use crate::harnesses::claude::search::{Hits, search};
use crate::harnesses::claude::{Session, store};
use crate::parallel;

#[derive(Args)]
pub struct Arguments {
    /// Substring or regular expression
    query: String,
    #[command(flatten)]
    project: ProjectArg,
    /// Search all discovered projects
    #[arg(long, short = 'a')]
    all: bool,
    /// Message role
    #[arg(long, short = 'r', value_enum, default_value_t = RoleArg::Both, allow_hyphen_values = true)]
    role: RoleArg,
    /// Adjacent messages on each side
    #[arg(
        long,
        short = 'c',
        value_name = "count",
        allow_hyphen_values = true,
        default_value = "0"
    )]
    context: String,
    /// Interpret the query as a regular expression
    #[arg(long, short = 'R')]
    regex: bool,
    /// Match case sensitively
    #[arg(long = "caseSensitive", short = 'C', alias = "case-sensitive")]
    case_sensitive: bool,
    /// Also search each session's subagent threads
    #[arg(long, short = 's')]
    subagents: bool,
    #[command(flatten)]
    format: FormatArg,
}

/// Matched messages and those around them, from one thread
struct Window<'a> {
    session: &'a Session,
    hits: &'a Hits,
    /// Indices into the thread's messages
    start: usize,
    end: usize,
}

pub fn run(arguments: &Arguments, out: &mut impl Write) -> Result<(), Failure> {
    let context = context(&arguments.context)?;
    let query = query(arguments)?;
    let project = arguments.project.project.as_deref();
    if arguments.all && project.is_some() {
        return Err(Failure::new("--project and --all are mutually exclusive."));
    }

    let projects = store::projects();
    let sessions = if arguments.all {
        resolve::listed(&projects)
    } else {
        resolve::listed(std::slice::from_ref(resolve::project(&projects, project)?))
    };
    let found = parallel::map(&sessions, |session| {
        search(session, &query, arguments.subagents)
    });
    let mut windows = Vec::new();
    for (session, found) in sessions.iter().zip(&found) {
        let threads = match found {
            Ok(threads) => threads,
            Err(error) => {
                eprintln!(
                    "Warning: skipped unreadable session {}: {error}",
                    session.row.id
                );
                continue;
            }
        };
        for hits in threads {
            for (start, end) in coalesce(&hits.matched, hits.messages.len(), context) {
                windows.push(Window {
                    session,
                    hits,
                    start,
                    end,
                });
            }
        }
    }

    if arguments.format.json() {
        print_json(arguments, context, &windows, out)?;
        return Ok(());
    }
    if windows.is_empty() {
        return Ok(());
    }
    let text: Vec<String> = windows.iter().map(format_window).collect();
    writeln!(out, "{}", text.join("\n\n"))?;
    Ok(())
}

fn context(value: &str) -> Result<usize, Failure> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(0);
    }
    value
        .parse()
        .ok()
        .filter(|&count: &usize| {
            value.bytes().all(|byte| byte.is_ascii_digit()) && count <= MAX_SAFE_INTEGER
        })
        .ok_or_else(|| Failure::new("--context must be a non-negative integer."))
}

fn query(arguments: &Arguments) -> Result<Query, Failure> {
    let text = arguments.query.as_str();
    if text.is_empty() {
        return Err(Failure::new("Search query cannot be empty."));
    }
    let role = arguments.role.role();
    if !arguments.regex {
        return Ok(Query::literal(text, arguments.case_sensitive, role));
    }
    Query::regex(text, arguments.case_sensitive, role).map_err(|error| {
        // The parser's message ends with a line that names the problem
        let error = error.to_string();
        let reason = error
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
            .trim_start_matches("error: ");
        Failure::new(format!("Invalid regular expression: /{text}/: {reason}"))
    })
}

/// The matches with `context` messages on each side, merged where they meet
fn coalesce(matched: &[usize], count: usize, context: usize) -> Vec<(usize, usize)> {
    let mut windows: Vec<(usize, usize)> = Vec::new();
    for &index in matched {
        let start = index.saturating_sub(context);
        let end = index.saturating_add(context).min(count.saturating_sub(1));
        match windows.last_mut() {
            Some((_, previous_end)) if start <= *previous_end + 1 => {
                *previous_end = (*previous_end).max(end);
            }
            _ => windows.push((start, end)),
        }
    }
    windows
}

fn messages<'a>(
    window: &'a Window<'_>,
) -> impl Iterator<Item = (usize, &'a crate::harnesses::claude::events::Event, bool)> {
    (window.start..=window.end).filter_map(|index| {
        let (position, event) = window.hits.messages.get(index)?;
        Some((position + 1, event, window.hits.matched.contains(&index)))
    })
}

fn format_window(window: &Window<'_>) -> String {
    let mut blocks = vec![session_frontmatter(
        window.session,
        window.hits.subagent.as_ref(),
    )];
    blocks.extend(messages(window).map(|(number, event, matched)| message(number, event, matched)));
    blocks.join("\n\n")
}

fn print_json(
    arguments: &Arguments,
    context: usize,
    windows: &[Window<'_>],
    out: &mut impl Write,
) -> Result<(), Failure> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Output<'a> {
        query: &'a str,
        role: &'static str,
        context: usize,
        regex: bool,
        case_sensitive: bool,
        matches: Vec<WindowJson<'a>>,
    }
    #[derive(Serialize)]
    struct WindowJson<'a> {
        session: SessionJson,
        subagent: Option<SubagentJson>,
        messages: Vec<MessageJson<'a>>,
    }
    #[derive(Serialize)]
    struct MessageJson<'a> {
        #[serde(flatten)]
        event: EventJson<'a>,
        #[serde(rename = "match")]
        matched: bool,
    }
    let matches = windows
        .iter()
        .map(|window| WindowJson {
            session: SessionJson::new(window.session),
            subagent: window.hits.subagent.as_ref().map(SubagentJson::new),
            messages: messages(window)
                .map(|(number, event, matched)| MessageJson {
                    event: EventJson::new(number, event),
                    matched,
                })
                .collect(),
        })
        .collect();
    let role = match arguments.role {
        RoleArg::User => "user",
        RoleArg::Assistant => "assistant",
        RoleArg::Both => "both",
    };
    crate::core::output::print_json(
        out,
        &Output {
            query: &arguments.query,
            role,
            context,
            regex: arguments.regex,
            case_sensitive: arguments.case_sensitive,
            matches,
        },
    )?;
    Ok(())
}
