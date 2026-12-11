use std::io::Write;

use clap::Args;
use serde::Serialize;

use super::event::{RowJson, outline_rows};
use super::render::{SessionJson, SubagentJson, session_frontmatter};
use super::thread::ThreadArgs;
use super::{EntryFlags, Failure, FormatArg, WindowArgs};
use crate::core::output::{output_width, print_json};

#[derive(Args)]
pub struct Arguments {
    #[command(flatten)]
    thread: ThreadArgs,
    #[command(flatten)]
    window: WindowArgs,
    #[command(flatten)]
    entries: EntryFlags,
    #[command(flatten)]
    format: FormatArg,
}

pub fn run(arguments: &Arguments, out: &mut impl Write) -> Result<(), Failure> {
    let thread = arguments.thread.read()?;
    let shown = arguments.entries.shown(&thread.events, None);
    let window = arguments.window.window(shown.len())?;
    let omitted_before = window.start;
    let omitted_after = shown.len() - window.end;
    let selected = shown.get(window).unwrap_or_default();

    if arguments.format.json() {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Output<'a> {
            session: SessionJson,
            subagent: Option<SubagentJson>,
            omitted_before: usize,
            omitted_after: usize,
            events: Vec<RowJson<'a>>,
        }
        let events = selected
            .iter()
            .map(|&(number, event)| RowJson::new(number, event))
            .collect();
        print_json(
            out,
            &Output {
                session: SessionJson::new(&thread.session),
                subagent: thread.subagent.as_ref().map(SubagentJson::new),
                omitted_before,
                omitted_after,
                events,
            },
        )?;
        return Ok(());
    }

    let mut lines = Vec::new();
    if omitted_before > 0 {
        lines.push(format!(
            "… {omitted_before} earlier activity events omitted"
        ));
    }
    lines.extend(outline_rows(selected, output_width()));
    if omitted_after > 0 {
        lines.push(format!("… {omitted_after} later activity events omitted"));
    }
    let frontmatter = session_frontmatter(&thread.session, thread.subagent.as_ref());
    writeln!(out, "{frontmatter}\n\n{}", lines.join("\n"))?;
    Ok(())
}
