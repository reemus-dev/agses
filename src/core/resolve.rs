//! Which project and which session the user named.

use std::cmp::Reverse;
use std::env;
use std::path::{Component, Path, PathBuf};

use super::contract::{Project, SessionRow};

const HEX_ID_LENGTH: usize = 14;

/// Why a project or session could not be resolved
#[derive(Debug)]
pub enum Unresolved {
    UnknownProject(String),
    AmbiguousProject {
        query: String,
        matches: Vec<String>,
    },
    /// No project contains the current directory
    NoProject,
    /// A transcript path that names no session
    UnknownPath(String),
    /// A transcript path whose session belongs to another project
    OtherProject {
        id: String,
        project: String,
        expected: String,
    },
    UnknownSession(String),
    AmbiguousSession {
        form: Form,
        text: String,
        matches: Vec<SessionRow>,
        /// Whether the matches came from more than one project
        across_projects: bool,
    },
}

/// The form of `SESSION` that matched more than one session
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    HexId,
    Name,
    IdPrefix,
}

/// Every listed session of the projects, newest activity first
pub fn listed<S: AsRef<SessionRow>>(projects: &[Project<S>]) -> Vec<&S> {
    let mut sessions: Vec<&S> = projects
        .iter()
        .flat_map(|project| &project.sessions)
        .collect();
    sessions.sort_by_key(|session| Reverse(session.as_ref().last_activity));
    sessions
}

/// The project `query` names: an exact path, else a unique case-insensitive
/// substring of one. Without a query, the closest project that contains the
/// current directory.
pub fn project<'a, S>(
    projects: &'a [Project<S>],
    query: Option<&str>,
) -> Result<&'a Project<S>, Unresolved> {
    let Some(query) = query.map(str::trim) else {
        return current_project(projects).ok_or(Unresolved::NoProject);
    };
    if query.is_empty() {
        return Err(Unresolved::UnknownProject(String::new()));
    }
    let path = expand_path(query);
    if let Some(exact) = projects
        .iter()
        .find(|project| Path::new(&project.path) == path)
    {
        return Ok(exact);
    }
    let needle = query.to_lowercase();
    let matches: Vec<&Project<S>> = projects
        .iter()
        .filter(|project| project.path.to_lowercase().contains(&needle))
        .collect();
    match matches.as_slice() {
        [] => Err(Unresolved::UnknownProject(query.to_owned())),
        [only] => Ok(only),
        _ => Err(Unresolved::AmbiguousProject {
            query: query.to_owned(),
            matches: matches.iter().map(|project| project.path.clone()).collect(),
        }),
    }
}

/// The session `text` names. A `.jsonl` path names its session in any
/// project. Other forms match within `project`, else within the closest
/// project that contains the current directory and then across all projects.
/// Without `text`, the project's most recently active session.
pub fn session<'a, S: AsRef<SessionRow>>(
    projects: &'a [Project<S>],
    text: Option<&str>,
    project: Option<&str>,
) -> Result<&'a S, Unresolved> {
    let Some(text) = text.map(str::trim) else {
        let project = self::project(projects, project)?;
        return project
            .sessions
            .first()
            .ok_or_else(|| Unresolved::UnknownProject(project.path.clone()));
    };

    if text.to_lowercase().ends_with(".jsonl") {
        let file = text.rsplit('/').next().unwrap_or(text);
        let id = file.strip_suffix(".jsonl").unwrap_or(file);
        let session = projects
            .iter()
            .flat_map(|project| project.sessions.iter().chain(&project.continued))
            .find(|session| session.as_ref().id == id)
            .ok_or_else(|| Unresolved::UnknownPath(text.to_owned()))?;
        if project.is_some() {
            let expected = self::project(projects, project)?;
            if session.as_ref().project != expected.path {
                return Err(Unresolved::OtherProject {
                    id: id.to_owned(),
                    project: session.as_ref().project.clone(),
                    expected: expected.path.clone(),
                });
            }
        }
        return Ok(session);
    }

    let unknown = || Unresolved::UnknownSession(text.to_owned());
    if project.is_some() {
        let project = self::project(projects, project)?;
        return find(std::slice::from_ref(project), text)?.ok_or_else(unknown);
    }
    if let Some(current) = current_project(projects)
        && let Some(found) = find(std::slice::from_ref(current), text)?
    {
        return Ok(found);
    }
    find(projects, text)?.ok_or_else(unknown)
}

/// The session `text` names in the projects: a 14-character Hex ID with no
/// fallback, an exact ID, an exact name, then a unique ID prefix. A continued
/// session matches all but the name, which it shares with the session that
/// continues it.
fn find<'a, S: AsRef<SessionRow>>(
    projects: &'a [Project<S>],
    text: &str,
) -> Result<Option<&'a S>, Unresolved> {
    let listed = listed(projects);
    let all: Vec<&S> = listed
        .iter()
        .copied()
        .chain(projects.iter().flat_map(|project| &project.continued))
        .collect();
    let needle = text.to_lowercase();
    if needle.is_empty() {
        return Ok(None);
    }
    let pick = |matches: Vec<&'a S>, form: Form| match matches.as_slice() {
        [] => Ok(None),
        [only] => Ok(Some(*only)),
        _ => Err(Unresolved::AmbiguousSession {
            form,
            text: text.to_owned(),
            matches: matches
                .iter()
                .map(|session| session.as_ref().clone())
                .collect(),
            across_projects: projects.len() > 1,
        }),
    };
    if needle.len() == HEX_ID_LENGTH && needle.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        let matches = all
            .iter()
            .copied()
            .filter(|session| session.as_ref().hex_id == needle);
        return pick(matches.collect(), Form::HexId);
    }
    if let Some(exact) = all.iter().find(|session| session.as_ref().id == needle) {
        return Ok(Some(exact));
    }
    let named = listed
        .iter()
        .copied()
        .filter(|session| session.as_ref().name.to_lowercase() == needle);
    if let Some(found) = pick(named.collect(), Form::Name)? {
        return Ok(Some(found));
    }
    let prefixed = all
        .iter()
        .copied()
        .filter(|session| session.as_ref().id.starts_with(&needle));
    pick(prefixed.collect(), Form::IdPrefix)
}

/// The closest project that contains the current directory
fn current_project<S>(projects: &[Project<S>]) -> Option<&Project<S>> {
    let current = env::current_dir().ok()?;
    projects
        .iter()
        .filter(|project| current.starts_with(normalize(Path::new(&project.path))))
        .fold(
            None,
            |closest: Option<&Project<S>>, project| match closest {
                Some(closest) if closest.path.len() >= project.path.len() => Some(closest),
                _ => Some(project),
            },
        )
}

/// A path as typed, with `~` for the home directory, made absolute
fn expand_path(input: &str) -> PathBuf {
    let home = || env::home_dir().unwrap_or_default();
    if input == "~" {
        return home();
    }
    if let Some(rest) = input.strip_prefix("~/") {
        return normalize(&home().join(rest));
    }
    normalize(&env::current_dir().unwrap_or_default().join(input))
}

/// A path without `.` and `..` components
fn normalize(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    normal
}
