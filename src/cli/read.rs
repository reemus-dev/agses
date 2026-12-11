use std::io::Write;

use clap::{ArgAction, Args, ValueEnum};
use serde::Serialize;

use super::event::{EventJson, compact, detail};
use super::render::{SessionJson, SubagentJson, session_frontmatter};
use super::thread::{ThreadArgs, entry};
use super::{Failure, FormatArg, WindowArgs, positive};
use crate::core::contract::Role;
use crate::core::output::print_json;
use crate::core::select::Filter;
use crate::harnesses::claude::events::Event;

#[derive(Args)]
pub struct Arguments {
    #[command(flatten)]
    thread: ThreadArgs,
    /// Message role
    #[arg(long, short = 'r', value_enum, default_value_t = RoleArg::Both)]
    role: RoleArg,
    /// Leave out tool calls
    #[arg(long = "no-tools", action = ArgAction::SetFalse)]
    tools: bool,
    /// Include attachment, meta, and system entries
    #[arg(long, short = 'x')]
    extra: bool,
    #[command(flatten)]
    window: WindowArgs,
    /// Read one outline entry in full
    #[arg(long, value_name = "position")]
    entry: Option<String>,
    /// Keep only the most recent events within an estimated token budget
    #[arg(long, short = 't', value_name = "count")]
    tokens: Option<String>,
    #[command(flatten)]
    format: FormatArg,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum RoleArg {
    User,
    Assistant,
    Both,
}

impl RoleArg {
    pub fn role(self) -> Option<Role> {
        match self {
            Self::User => Some(Role::User),
            Self::Assistant => Some(Role::Assistant),
            Self::Both => None,
        }
    }
}

#[derive(Serialize)]
struct Output<T> {
    session: SessionJson,
    subagent: Option<SubagentJson>,
    #[serde(flatten)]
    content: T,
}

pub fn run(arguments: &Arguments, out: &mut impl Write) -> Result<(), Failure> {
    let budget = arguments
        .tokens
        .as_deref()
        .map(|tokens| positive(tokens, "--tokens"))
        .transpose()?;
    let thread = arguments.thread.read()?;
    let session = || SessionJson::new(&thread.session);
    let subagent = || thread.subagent.as_ref().map(SubagentJson::new);

    if let Some(text) = &arguments.entry {
        let number = positive(text, "--entry")?;
        let event = entry(&thread.events, &number.to_string())?;
        if arguments.format.json() {
            #[derive(Serialize)]
            struct One<'a> {
                event: EventJson<'a>,
            }
            let content = One {
                event: EventJson::new(number, event),
            };
            print_json(
                out,
                &Output {
                    session: session(),
                    subagent: subagent(),
                    content,
                },
            )?;
            return Ok(());
        }
        writeln!(out, "{}", detail(number, event))?;
        return Ok(());
    }

    let filter = Filter {
        role: arguments.role.role(),
        tools: arguments.tools,
        extra: arguments.extra,
    };
    let shown: Vec<(usize, &Event)> = thread
        .events
        .iter()
        .enumerate()
        .map(|(index, event)| (index + 1, event))
        .filter(|(_, event)| filter.shows(event.body.kind()))
        .collect();
    let window = arguments.window.window(shown.len())?;
    let mut selected = shown.get(window).unwrap_or_default();
    if let Some(budget) = budget {
        selected = within_budget(selected, budget);
    }

    if arguments.format.json() {
        #[derive(Serialize)]
        struct Many<'a> {
            events: Vec<EventJson<'a>>,
        }
        let events = selected
            .iter()
            .map(|&(number, event)| EventJson::new(number, event))
            .collect();
        print_json(
            out,
            &Output {
                session: session(),
                subagent: subagent(),
                content: Many { events },
            },
        )?;
        return Ok(());
    }

    let mut blocks = vec![session_frontmatter(
        &thread.session,
        thread.subagent.as_ref(),
    )];
    blocks.extend(
        selected
            .iter()
            .map(|&(number, event)| compact(number, event)),
    );
    writeln!(out, "{}", blocks.join("\n\n"))?;
    Ok(())
}

/// The most recent events whose text fits the budget, counting a token as four
/// UTF-16 units of the text `read` prints, rounded up
fn within_budget<'a, 'b>(
    events: &'a [(usize, &'b Event)],
    budget: usize,
) -> &'a [(usize, &'b Event)] {
    let mut tokens = 0;
    let mut start = events.len();
    for &(number, event) in events.iter().rev() {
        let next = compact(number, event).encode_utf16().count().div_ceil(4);
        if tokens + next > budget {
            break;
        }
        tokens += next;
        start -= 1;
    }
    events.get(start..).unwrap_or_default()
}
