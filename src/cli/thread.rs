//! The thread a command reads: a session's main thread, or a subagent's.

use clap::Args;

use super::{Failure, Target};
use crate::core::resolve;
use crate::harnesses::claude::events::Event;
use crate::harnesses::claude::{self, Session, Subagent, store};

/// A session, and the subagent whose thread `--subagent` picks
#[derive(Args)]
pub struct ThreadArgs {
    #[command(flatten)]
    pub target: Target,
    /// Use this subagent's thread instead (id, prefix, or linked entry ref)
    #[arg(long, short = 's', value_name = "id|ref", allow_hyphen_values = true)]
    pub subagent: Option<String>,
}

pub struct Thread {
    pub session: Session,
    pub subagent: Option<Subagent>,
    pub events: Vec<Event>,
}

impl ThreadArgs {
    pub fn read(&self) -> Result<Thread, Failure> {
        let session = resolve_session(&self.target)?;
        let subagents = claude::subagents(&session);
        let Some(query) = self.subagent.as_deref().map(str::trim) else {
            let events = claude::session_events(&session, &subagents).map_err(unreadable)?;
            return Ok(Thread {
                session,
                subagent: None,
                events,
            });
        };

        let subagent = if !query.is_empty() && query.bytes().all(|byte| byte.is_ascii_digit()) {
            let events = claude::session_events(&session, &subagents).map_err(unreadable)?;
            let body = &entry(&events, query)?.body;
            match (body.subagent(), body.workflow()) {
                (Some(id), _) => find_subagent(&subagents, id)?,
                (None, Some(launch)) => {
                    return Err(Failure::new(format!(
                        "Session entry #{query} names workflow run {}. List its agents with `agses workflows --run {query}`.",
                        launch.run_id
                    )));
                }
                (None, None) => {
                    return Err(Failure::new(format!(
                        "Session entry #{query} does not name a subagent."
                    )));
                }
            }
        } else {
            find_subagent(&subagents, query.strip_prefix('@').unwrap_or(query))?
        };
        let events = claude::subagent_events(&subagents, &subagent).map_err(unreadable)?;
        Ok(Thread {
            session,
            subagent: Some(subagent),
            events,
        })
    }
}

pub fn resolve_session(target: &Target) -> Result<Session, Failure> {
    let projects = store::projects();
    let session = resolve::session(
        &projects,
        target.session.as_deref(),
        target.project.project.as_deref(),
    )?;
    Ok(session.clone())
}

/// The event that the 1-based number `entry` names
pub fn entry<'a>(events: &'a [Event], entry: &str) -> Result<&'a Event, Failure> {
    entry
        .parse::<usize>()
        .ok()
        .and_then(|number| events.get(number.checked_sub(1)?))
        .ok_or_else(|| Failure::new(format!("Session entry #{entry} does not exist.")))
}

pub fn unreadable(error: std::io::Error) -> Failure {
    Failure::new(error.to_string())
}

/// An exact subagent id, then a unique id prefix
fn find_subagent(subagents: &[Subagent], text: &str) -> Result<Subagent, Failure> {
    let needle = text.to_lowercase();
    let unknown = || Failure::new(format!("Unknown subagent \"{text}\" in this session."));
    if needle.is_empty() {
        return Err(unknown());
    }
    if let Some(exact) = subagents.iter().find(|subagent| subagent.id == needle) {
        return Ok(exact.clone());
    }
    let matches: Vec<&Subagent> = subagents
        .iter()
        .filter(|subagent| subagent.id.starts_with(&needle))
        .collect();
    match matches.as_slice() {
        [] => Err(unknown()),
        [only] => Ok((*only).clone()),
        _ => {
            let lines: Vec<String> = matches
                .iter()
                .map(|subagent| {
                    format!(
                        "  {}  {}",
                        subagent.id,
                        subagent.description.as_deref().unwrap_or_default()
                    )
                })
                .collect();
            Err(Failure::new(format!(
                "Ambiguous subagent ID prefix \"{text}\". Matches:\n{}",
                lines.join("\n")
            )))
        }
    }
}
