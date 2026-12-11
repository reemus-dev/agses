use std::cmp::Reverse;
use std::io::Write;

use clap::Args;
use jiff::Timestamp;
use serde::Serialize;

use super::render::{date, date_time, iso, size};
use super::{Failure, FormatArg};
use crate::core::output::{output_width, print_json, table};
use crate::harnesses::claude::store;

#[derive(Args)]
pub struct Arguments {
    #[command(flatten)]
    format: FormatArg,
}

struct Summary {
    project: String,
    sessions: usize,
    size: u64,
    first_session: Option<Timestamp>,
    last_activity: Timestamp,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SummaryJson {
    project: String,
    sessions: usize,
    size: u64,
    first_session: Option<String>,
    last_activity: String,
}

pub fn run(arguments: &Arguments, out: &mut impl Write) -> Result<(), Failure> {
    let mut summaries: Vec<Summary> = store::projects()
        .iter()
        .filter_map(|project| {
            let latest = project.sessions.first()?;
            Some(Summary {
                project: project.path.clone(),
                sessions: project.sessions.len(),
                size: project
                    .sessions
                    .iter()
                    .map(|session| session.row.size)
                    .sum(),
                first_session: project
                    .sessions
                    .iter()
                    .filter_map(|session| session.row.created)
                    .min(),
                last_activity: latest.row.last_activity,
            })
        })
        .collect();
    summaries.sort_by_key(|summary| Reverse(summary.last_activity));

    if arguments.format.json() {
        #[derive(Serialize)]
        struct Output {
            projects: Vec<SummaryJson>,
        }
        let projects = summaries
            .into_iter()
            .map(|summary| SummaryJson {
                project: summary.project,
                sessions: summary.sessions,
                size: summary.size,
                first_session: summary.first_session.map(iso),
                last_activity: iso(summary.last_activity),
            })
            .collect();
        print_json(out, &Output { projects })?;
        return Ok(());
    }

    let width = output_width();
    let first_session = width >= 60;
    let mut headers = vec!["Project", "Sessions", "Size"];
    if first_session {
        headers.push("First session");
    }
    headers.push("Last activity");
    let rows: Vec<Vec<String>> = summaries
        .iter()
        .map(|summary| {
            let mut row = vec![
                summary.project.clone(),
                summary.sessions.to_string(),
                size(summary.size),
            ];
            if first_session {
                row.push(date(summary.first_session));
            }
            row.push(date_time(Some(summary.last_activity)));
            row
        })
        .collect();
    writeln!(out, "{}", table(&headers, &rows, &[0], width))?;
    Ok(())
}
