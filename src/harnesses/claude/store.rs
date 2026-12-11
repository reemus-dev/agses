//! Where Claude Code keeps sessions, and which project each belongs to.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use indexmap::map::Entry;
use sha2::{Digest, Sha256};

use super::metadata::{self, Metadata, Scan};
use super::{Continued, Project, Session};
use crate::core::contract::SessionRow;
use crate::parallel;

const HEX_ID_LENGTH: usize = 14;
const FOLDER_NAME_LENGTH: usize = 200;

/// The config directory: `CLAUDE_CONFIG_DIR`, as Claude Code reads it, else
/// `~/.claude`
pub fn config_dir() -> PathBuf {
    env::var_os("CLAUDE_CONFIG_DIR").map_or_else(
        || env::home_dir().unwrap_or_default().join(".claude"),
        PathBuf::from,
    )
}

/// All sessions, newest first, grouped into projects: the directory each
/// session's folder is named after, else the session's first recorded cwd. A
/// continued session joins the project of the listed session that continues
/// it. A session without a recorded cwd belongs to no project.
pub fn projects() -> Vec<Project> {
    let transcripts = transcripts(&config_dir().join("projects"));
    let paths: Vec<(&String, &PathBuf)> = transcripts.iter().collect();
    let scans = parallel::map(&paths, |(_, transcript)| metadata::read(transcript).ok());
    let scanned: Vec<(&str, &Path, &Scan)> = paths
        .iter()
        .zip(&scans)
        .filter_map(|((id, transcript), scan)| {
            Some((id.as_str(), transcript.as_path(), scan.as_ref()?))
        })
        .collect();
    let sessions: Vec<(&str, &Path, &Metadata)> = scanned
        .iter()
        .filter_map(|(id, transcript, scan)| Some((*id, *transcript, scan.metadata.as_ref()?)))
        .collect();

    let folder = |transcript: &Path| -> String {
        transcript
            .parent()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut folder_paths: IndexMap<String, &str> = IndexMap::new();
    for (_, transcript, metadata) in &sessions {
        if let Some(cwd) = metadata.cwd.as_deref().filter(|cwd| !cwd.is_empty()) {
            let folder = folder(transcript);
            if names_folder(cwd, &folder) {
                folder_paths.insert(folder, cwd);
            }
        }
    }
    let mut own_projects: IndexMap<&str, &str> = IndexMap::new();
    for (id, transcript, metadata) in &sessions {
        if let Some(cwd) = metadata.cwd.as_deref().filter(|cwd| !cwd.is_empty()) {
            let project = folder_paths
                .get(&folder(transcript))
                .copied()
                .unwrap_or(cwd);
            own_projects.insert(id, project);
        }
    }

    // Continuing session ID → ID of the session it continues. A session stays
    // listed until a listed session continues it.
    let continuations: IndexMap<&str, &str> = scanned
        .iter()
        .filter_map(|(id, _, scan)| Some((scan.continued_in.as_deref()?, *id)))
        .filter(|(next, _)| own_projects.contains_key(next))
        .collect();
    let continued_in: IndexMap<&str, &str> = continuations
        .iter()
        .map(|(&next, &earlier)| (earlier, next))
        .collect();
    let project_of = |id: &str| -> Option<&str> {
        let mut seen = HashSet::from([id]);
        let mut latest = id;
        while let Some(&next) = continued_in.get(latest) {
            if !seen.insert(next) {
                break;
            }
            latest = next;
        }
        own_projects.get(latest).copied()
    };

    let mut found: Vec<(bool, &str, Session)> = sessions
        .iter()
        .filter_map(|(id, transcript, metadata)| {
            let project = project_of(id)?;
            let mut continues: Vec<Continued> = Vec::new();
            let mut earlier = continuations.get(id);
            while let Some(&id) = earlier {
                if continues.iter().any(|session| session.id == id) {
                    break;
                }
                let Some(transcript) = transcripts.get(id) else {
                    break;
                };
                continues.insert(
                    0,
                    Continued {
                        id: id.to_owned(),
                        transcript: transcript.clone(),
                    },
                );
                earlier = continuations.get(id);
            }
            let session = Session {
                row: SessionRow {
                    id: (*id).to_owned(),
                    hex_id: hex_id(id),
                    project: project.to_owned(),
                    name: metadata.name.clone(),
                    created: metadata.created,
                    last_activity: metadata.modified,
                    size: metadata.size,
                },
                first_prompt: metadata.first_prompt.clone(),
                transcript: transcript.to_path_buf(),
                continues,
            };
            Some((continued_in.contains_key(id), project, session))
        })
        .collect();
    // Listed sessions go first, so a project takes the place of its newest
    // listed session
    found.sort_by(|(left_continued, _, left), (right_continued, _, right)| {
        left_continued
            .cmp(right_continued)
            .then_with(|| left.row.newest_first(&right.row))
    });
    let mut projects: IndexMap<&str, Project> = IndexMap::new();
    for (continued, project, session) in found {
        let record = projects.entry(project).or_insert_with(|| Project {
            path: project.to_owned(),
            sessions: Vec::new(),
            continued: Vec::new(),
        });
        if continued {
            record.continued.push(session);
        } else {
            record.sessions.push(session);
        }
    }
    projects.into_values().collect()
}

fn hex_id(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    let mut hex = String::with_capacity(HEX_ID_LENGTH);
    for byte in digest.iter().take(HEX_ID_LENGTH / 2) {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

/// Whether Claude Code files sessions started in `cwd` under `folder`: the path
/// with every character other than an ASCII letter or digit replaced by `-`,
/// cut and hashed past 200 characters
fn names_folder(cwd: &str, folder: &str) -> bool {
    // One `-` for each UTF-16 unit, as Claude Code writes the name
    let name: String = cwd
        .encode_utf16()
        .map(|unit| match u8::try_from(unit) {
            Ok(byte) if byte.is_ascii_alphanumeric() => char::from(byte),
            _ => '-',
        })
        .collect();
    match name.get(..FOLDER_NAME_LENGTH) {
        Some(start) if name.len() > FOLDER_NAME_LENGTH => folder
            .strip_prefix(start)
            .is_some_and(|rest| rest.starts_with('-')),
        _ => name == folder,
    }
}

/// Session ID → transcript path, for each `<folder>/<uuid>.jsonl` below
/// `projects`. A session in two folders takes the transcript written last,
/// then the greater path.
fn transcripts(projects: &Path) -> IndexMap<String, PathBuf> {
    let modified = |path: &Path| fs::metadata(path).and_then(|file| file.modified()).ok();
    let mut transcripts: IndexMap<String, PathBuf> = IndexMap::new();
    let folders =
        entries(projects).filter(|folder| folder.file_type().is_ok_and(|kind| kind.is_dir()));
    for folder in folders {
        for file in entries(&folder.path()) {
            if !file.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let name = file.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".jsonl")) else {
                continue;
            };
            if !is_session_id(id) {
                continue;
            }
            let path = file.path();
            match transcripts.entry(id.to_owned()) {
                Entry::Vacant(slot) => {
                    slot.insert(path);
                }
                Entry::Occupied(mut kept) => {
                    if (modified(&path), &path) > (modified(kept.get()), kept.get()) {
                        kept.insert(path);
                    }
                }
            }
        }
    }
    transcripts
}

/// The entries of a directory, none if it cannot be listed
pub(super) fn entries(directory: &Path) -> impl Iterator<Item = fs::DirEntry> + use<> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
}

/// A UUID in any case
fn is_session_id(text: &str) -> bool {
    let groups = [8, 4, 4, 4, 12];
    let mut parts = text.split('-');
    groups.iter().all(|&length| {
        parts.next().is_some_and(|part| {
            part.len() == length && part.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    }) && parts.next().is_none()
}
