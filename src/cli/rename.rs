use std::io::Write;

use clap::Args;

use super::render::preview;
use super::{Failure, ProjectArg};
use crate::core::resolve;
use crate::harnesses::claude::{rename, store};

#[derive(Args)]
pub struct Arguments {
    /// Session path, UUID/prefix, 14-char Hex ID, or exact name
    session: String,
    /// New session name
    name: String,
    #[command(flatten)]
    project: ProjectArg,
}

pub fn run(arguments: &Arguments, out: &mut impl Write) -> Result<(), Failure> {
    let name = arguments.name.trim();
    if name.is_empty() {
        return Err(Failure::new("The new name must not be empty."));
    }
    let projects = store::projects();
    let selected = resolve::session(
        &projects,
        Some(&arguments.session),
        arguments.project.project.as_deref(),
    )?;
    // Claude Code names a continued session from the transcript continuing it
    let id = &selected.row.id;
    let session = resolve::listed(&projects)
        .into_iter()
        .find(|session| {
            &session.row.id == id || session.continues.iter().any(|earlier| &earlier.id == id)
        })
        .ok_or_else(|| Failure::new(format!("Session {id} no longer exists.")))?;
    rename::rename(session, name).map_err(|error| Failure::new(error.to_string()))?;
    writeln!(
        out,
        "Renamed {} from \"{}\" to \"{name}\".",
        session.row.hex_id,
        preview(&session.row.name, 80)
    )?;
    Ok(())
}
