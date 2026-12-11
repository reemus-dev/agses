use std::io::Write;

use clap::Args;
use jiff::Timestamp;
use serde::Serialize;

use super::render::{SessionJson, date_time, duration, preview, size};
use super::{Failure, FormatArg, ProjectArg, positive};
use crate::core::output::{output_width, print_json, table};
use crate::core::resolve;
use crate::harnesses::claude::store;

#[derive(Args, Default)]
pub struct Arguments {
    #[command(flatten)]
    project: ProjectArg,
    /// List sessions across all projects
    #[arg(long, short = 'a')]
    all: bool,
    /// Show at most this many sessions
    #[arg(long, value_name = "count", allow_hyphen_values = true)]
    limit: Option<String>,
    /// Show each transcript's size
    #[arg(long)]
    size: bool,
    #[command(flatten)]
    format: FormatArg,
}

pub fn run(arguments: &Arguments, out: &mut impl Write) -> Result<(), Failure> {
    let project = arguments.project.project.as_deref();
    if arguments.all && project.is_some() {
        return Err(Failure::new("--project and --all are mutually exclusive."));
    }
    let limit = arguments
        .limit
        .as_deref()
        .map(|limit| positive(limit, "--limit"))
        .transpose()?;
    let projects = store::projects();
    let mut sessions = if arguments.all {
        resolve::listed(&projects)
    } else {
        resolve::listed(std::slice::from_ref(resolve::project(&projects, project)?))
    };
    if let Some(limit) = limit {
        sessions.truncate(limit);
    }

    if arguments.format.json() {
        #[derive(Serialize)]
        struct Output {
            sessions: Vec<SessionJson>,
        }
        let sessions = sessions.into_iter().map(SessionJson::new).collect();
        print_json(out, &Output { sessions })?;
        return Ok(());
    }

    // Across projects, the project path takes the room of the creation time
    // and first prompt
    let width = output_width();
    let now = Timestamp::now();
    let name = width >= 25;
    let idle = width >= 35;
    let created = !arguments.all && width >= 70;
    let first_prompt = !arguments.all && width >= 90;
    let mut headers = vec!["Hex ID"];
    let columns = [
        (name, "Name"),
        (arguments.all, "Project"),
        (created, "Created"),
        (idle, "Idle"),
        (arguments.size, "Size"),
        (first_prompt, "First prompt"),
    ];
    headers.extend(
        columns
            .iter()
            .filter(|(shown, _)| *shown)
            .map(|(_, header)| *header),
    );
    let rows: Vec<Vec<String>> = sessions
        .iter()
        .map(|session| {
            let row = &session.row;
            let mut cells = vec![row.hex_id.clone()];
            if name {
                cells.push(preview(&row.name, 80));
            }
            if arguments.all {
                cells.push(row.project.clone());
            }
            if created {
                cells.push(date_time(row.created));
            }
            if idle {
                let since = now.as_millisecond() - row.last_activity.as_millisecond();
                cells.push(duration(Some(since.max(0) as f64)));
            }
            if arguments.size {
                cells.push(size(row.size));
            }
            if first_prompt {
                cells.push(preview(session.first_prompt.as_deref().unwrap_or("-"), 80));
            }
            cells
        })
        .collect();
    // The name identifies a session, so it gives up room last
    let flexible: Vec<usize> = ["First prompt", "Project", "Name"]
        .iter()
        .filter_map(|header| headers.iter().position(|shown| shown == header))
        .collect();
    writeln!(out, "{}", table(&headers, &rows, &flexible, width))?;
    Ok(())
}
