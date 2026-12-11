//! The command layer: the command tree, one handler per command, and how
//! entries, errors and listings print.

mod event;
mod outline;
mod projects;
mod read;
mod rename;
mod render;
mod search;
mod sessions;
mod thread;
mod workflows;

use std::io::{self, Write};
use std::{env, fmt};

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{ArgAction, Args, CommandFactory as _, Parser, Subcommand, ValueEnum};

use crate::core::contract::Role;
use crate::core::resolve::{Form, Unresolved};
use crate::core::select::Filter;
use crate::harnesses::claude::events::Event;

/// Discover, inspect, search, and rename Claude Code sessions.
#[derive(Parser)]
#[command(
    name = "agses",
    disable_version_flag = true,
    after_help = GUIDE,
    args_override_self = true
)]
struct Cli {
    /// Print the version
    #[arg(long, short = 'v')]
    version: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List projects found in Claude Code session metadata.
    Projects(projects::Arguments),
    /// List sessions for a resolved Claude Code project or all projects.
    Sessions(sessions::Arguments),
    /// Read messages and tool calls on a session's main thread or a subagent's
    /// thread.
    Read(read::Arguments),
    /// Outline activity on a Claude Code session's main thread or a subagent's
    /// thread.
    Outline(outline::Arguments),
    /// Search user and assistant message text across sessions.
    Search(search::Arguments),
    /// List a Claude Code session's workflow runs, or show one run's agents by
    /// phase.
    Workflows(workflows::Arguments),
    /// Rename a Claude Code session, as /rename does.
    Rename(rename::Arguments),
    /// Print a shell completion script.
    Complete { shell: clap_complete::Shell },
}

const GUIDE: &str = "\
Find sessions:
  agses projects
  agses sessions --project /path/to/project
  agses sessions --all --limit 20
  agses search \"query\" --project /path/to/project
  agses search \"query\" --all --context 1

Inspect a session:
  agses outline SESSION --last 40
  agses read SESSION --entry 20
  agses read SESSION --no-tools --tokens 80000
  agses outline SESSION --subagent SUBAGENT_ID
  agses read SESSION --subagent SUBAGENT_ID --entry 12
  agses workflows SESSION
  agses workflows SESSION --run RUN_ID

Rename a session:
  agses rename SESSION \"New name\"

Selection rules:
- SESSION accepts a .jsonl path, UUID or prefix, 14-character Hex ID, or exact
  name.
- Projects are recorded session working directories. --project takes an exact
  path or unique substring. Otherwise the closest project containing the
  current directory is used.
- Without --project, SESSION falls back to all projects when the current
  directory has no project or no match. An ambiguous match across projects
  lists each candidate with its project. Pick one with --project or its Hex ID.
- Omit SESSION to use the most recently active session in the resolved project.
- `agses` alone runs `agses sessions`. `sessions --all` lists every project's
  sessions, newest activity first. --limit N caps the listing, and --size adds
  each transcript's size.
- read, outline and search cover the session's main thread, including history
  before each compaction.
- Outline rows that spawn, message, or report back from a subagent show
  @SUBAGENT_ID. Pass it, a unique prefix, or the row's ref (131) to --subagent
  on outline and read to use that subagent's thread, numbered with its own
  refs. `search --subagents` also searches subagent threads. Workflow agents
  are subagents too.
- Workflow calls and their task notifications show @wf_RUN_ID. `workflows`
  lists the session's runs. --run takes a run ID, a unique prefix (wf_
  optional), or a linked row's ref (40), and shows the run's agents by phase.
  An all-digit value is always a ref.
- Outline #N references number every event, including the attachment, meta,
  and system entries that only --extra shows. Inspect one in full with
  `read --entry N`.
- Add --format json for structured output.";

// ── Shared flags ────────────────────────────────────────────────────────

/// The session a command reads
#[derive(Args)]
struct Target {
    /// Session path, UUID/prefix, 14-char Hex ID, or exact name
    session: Option<String>,
    #[command(flatten)]
    project: ProjectArg,
}

#[derive(Args, Default)]
struct ProjectArg {
    /// Project path or unique cwd substring
    #[arg(long, short = 'p', allow_hyphen_values = true)]
    project: Option<String>,
}

#[derive(Args, Default)]
struct FormatArg {
    /// Output format
    #[arg(long, short = 'f', value_enum, default_value_t = Format::Text, allow_hyphen_values = true)]
    format: Format,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
enum Format {
    #[default]
    Text,
    Json,
}

impl FormatArg {
    fn json(&self) -> bool {
        self.format == Format::Json
    }
}

/// `--first` and `--last`
#[derive(Args)]
struct WindowArgs {
    /// Show the first events
    #[arg(long, value_name = "count", allow_hyphen_values = true)]
    first: Option<String>,
    /// Show the last events
    #[arg(long, value_name = "count", allow_hyphen_values = true)]
    last: Option<String>,
}

impl WindowArgs {
    /// The rows kept of `count` rows
    fn window(&self, count: usize) -> Result<std::ops::Range<usize>, Failure> {
        if self.first.is_some() && self.last.is_some() {
            return Err(Failure::new("--first and --last are mutually exclusive."));
        }
        let last = self
            .last
            .as_deref()
            .map(|last| positive(last, "--last"))
            .transpose()?;
        let first = self
            .first
            .as_deref()
            .map(|first| positive(first, "--first"))
            .transpose()?;
        Ok(crate::core::select::window(count, first, last))
    }
}

/// `--no-tools` and `--extra`
#[derive(Args)]
struct EntryFlags {
    /// Leave out tool calls
    #[arg(long = "no-tools", action = ArgAction::SetFalse, overrides_with = "with_tools")]
    tools: bool,
    /// Include tool calls, as without `--no-tools`
    #[arg(long = "tools", hide = true, overrides_with = "tools")]
    with_tools: bool,
    /// Include attachment, meta, and system entries
    #[arg(long, short = 'x')]
    extra: bool,
}

impl EntryFlags {
    /// The events these flags and `role` show, each with its number. Hidden
    /// events keep their numbers.
    fn shown<'a>(&self, events: &'a [Event], role: Option<Role>) -> Vec<(usize, &'a Event)> {
        let filter = Filter {
            role,
            tools: self.tools,
            extra: self.extra,
        };
        events
            .iter()
            .enumerate()
            .map(|(index, event)| (index + 1, event))
            .filter(|(_, event)| filter.shows(event.body.kind()))
            .collect()
    }
}

// ── Running ─────────────────────────────────────────────────────────────

/// Why a command failed
pub enum Failure {
    /// A message for the user, after `Error: `
    Message(String),
    /// A usage error, already in its words
    Usage(String),
    /// A failed write
    Output(io::Error),
}

impl Failure {
    fn new(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Output(error)
    }
}

impl From<Unresolved> for Failure {
    fn from(unresolved: Unresolved) -> Self {
        Self::Message(unresolved_message(&unresolved))
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message(message) => write!(formatter, "Error: {message}"),
            Self::Usage(text) => formatter.write_str(text),
            Self::Output(error) => write!(formatter, "Error: {error}"),
        }
    }
}

/// Parse the command line and run the command it names
pub fn run(out: &mut impl Write) -> Result<(), Failure> {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.kind() == ErrorKind::DisplayHelp => {
            write!(out, "{}", error.render())?;
            return Ok(());
        }
        Err(error) => return Err(Failure::Usage(usage_error(&error))),
    };
    if cli.version {
        writeln!(out, "{}", env!("CARGO_PKG_VERSION"))?;
        return Ok(());
    }
    match cli.command {
        Some(Command::Projects(arguments)) => projects::run(&arguments, out),
        Some(Command::Sessions(arguments)) => sessions::run(&arguments, out),
        None => sessions::run(&sessions::Arguments::default(), out),
        Some(Command::Read(arguments)) => read::run(&arguments, out),
        Some(Command::Outline(arguments)) => outline::run(&arguments, out),
        Some(Command::Search(arguments)) => search::run(&arguments, out),
        Some(Command::Workflows(arguments)) => workflows::run(&arguments, out),
        Some(Command::Rename(arguments)) => rename::run(&arguments, out),
        Some(Command::Complete { shell }) => {
            // Into a buffer, since clap_complete panics on a closed pipe
            let mut script = Vec::new();
            clap_complete::generate(shell, &mut Cli::command(), "agses", &mut script);
            out.write_all(&script)?;
            Ok(())
        }
    }
}

/// A usage error, in the words the rest of the tool uses where it has them.
/// An option is named as typed, which clap's message does not keep.
fn usage_error(error: &clap::Error) -> String {
    let typed: Vec<String> = env::args().skip(1).collect();
    let invalid = match error.get(ContextKind::InvalidArg) {
        Some(ContextValue::String(argument)) => Some(argument.as_str()),
        _ => None,
    };
    match (error.kind(), invalid) {
        (ErrorKind::UnknownArgument, Some(argument)) if argument.starts_with('-') => {
            let option = typed
                .iter()
                .find(|typed| {
                    typed.as_str() == argument
                        || typed
                            .strip_prefix(argument)
                            .is_some_and(|rest| rest.starts_with('='))
                })
                .map_or(argument, String::as_str);
            format!("Error: Unknown option: {option}")
        }
        (ErrorKind::UnknownArgument, Some(_)) => "Error: Too many positional arguments.".to_owned(),
        (ErrorKind::InvalidValue, Some(argument)) if matches!(error.get(ContextKind::InvalidValue), Some(ContextValue::String(value)) if value.is_empty()) =>
        {
            // Only the last argument can lack its value
            let option = typed.last().map_or_else(
                || argument.split(' ').next().unwrap_or(argument),
                String::as_str,
            );
            format!("Error: Option {option} requires a value.")
        }
        _ => error.render().to_string().trim_end().to_owned(),
    }
}

/// A count that must be a positive integer
fn positive(value: &str, option: &str) -> Result<usize, Failure> {
    let valid = value.bytes().next().is_some_and(|byte| byte != b'0')
        && value.bytes().all(|byte| byte.is_ascii_digit());
    value
        .parse()
        .ok()
        .filter(|&count: &usize| valid && count <= MAX_SAFE_INTEGER)
        .ok_or_else(|| Failure::new(format!("{option} must be a positive integer.")))
}

/// The largest integer that 0.3 accepted, 2^53 - 1
const MAX_SAFE_INTEGER: usize = (1 << 53) - 1;

fn unresolved_message(unresolved: &Unresolved) -> String {
    match unresolved {
        Unresolved::UnknownProject(query) => format!("Unknown project \"{query}\"."),
        Unresolved::AmbiguousProject { query, matches } => {
            let lines: Vec<String> = matches.iter().map(|path| format!("  {path}")).collect();
            format!("Ambiguous project \"{query}\". Matches:\n{}", lines.join("\n"))
        }
        Unresolved::NoProject => "Could not resolve a Claude Code project from the current directory. Use --project <path-or-query>, or run `agses help`.".to_owned(),
        Unresolved::UnknownPath(path) => format!("No Claude Code session found for \"{path}\"."),
        Unresolved::OtherProject {
            id,
            project,
            expected,
        } => format!("Session {id} belongs to {project}, not {expected}."),
        Unresolved::UnknownSession(text) => {
            format!("Unknown session ID, prefix, Hex ID, or name \"{text}\".")
        }
        Unresolved::AmbiguousSession {
            form,
            text,
            matches,
            several_projects,
        } => {
            let form = match form {
                Form::HexId => "Hex ID",
                Form::Name => "name",
                Form::IdPrefix => "ID prefix",
            };
            let lines: Vec<String> = matches
                .iter()
                .map(|session| {
                    if *several_projects {
                        format!(
                            "  {}  {}  {}  {}",
                            session.hex_id, session.id, session.project, session.name
                        )
                    } else {
                        format!("  {}  {}  {}", session.hex_id, session.id, session.name)
                    }
                })
                .collect();
            format!(
                "Ambiguous session {form} \"{text}\". Matches:\n{}",
                lines.join("\n")
            )
        }
    }
}
