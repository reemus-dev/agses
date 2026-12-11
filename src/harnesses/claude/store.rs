//! Where Claude Code keeps sessions, and which project each belongs to.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::env;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use indexmap::map::Entry;
use jiff::Timestamp;
use sha2::{Digest, Sha256};

use super::metadata::{self, Metadata};
use super::{Continued, Project, Session};
use crate::core::contract::SessionRow;
use crate::json::Record;
use crate::parallel;

const HEX_ID_LENGTH: usize = 14;
/// How much of a transcript's end to search for its `continued-in` entry
const TAIL_BYTES: u64 = metadata::SCAN_BYTES;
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
    let metadata = parallel::map(&paths, |(_, transcript)| {
        metadata::read(transcript).ok().flatten()
    });
    let sessions: Vec<(&str, &Path, Metadata)> = paths
        .iter()
        .zip(metadata)
        .filter_map(|((id, transcript), metadata)| {
            Some((id.as_str(), transcript.as_path(), metadata?))
        })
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

    // A session stays listed until a listed session continues it
    let continuations: IndexMap<String, String> = continuations(&transcripts)
        .into_iter()
        .filter(|(next, _)| own_projects.contains_key(next.as_str()))
        .collect();
    let continued_in: IndexMap<&str, &str> = continuations
        .iter()
        .map(|(next, earlier)| (earlier.as_str(), next.as_str()))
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

    let mut newest_first: Vec<&(&str, &Path, Metadata)> = sessions.iter().collect();
    newest_first.sort_by(|(left_id, _, left), (right_id, _, right)| {
        right
            .modified
            .cmp(&left.modified)
            .then_with(|| left_id.cmp(right_id))
    });
    let mut projects: IndexMap<&str, Project> = IndexMap::new();
    for (id, transcript, metadata) in newest_first {
        let Some(project) = project_of(id) else {
            continue;
        };
        let mut continues: Vec<Continued> = Vec::new();
        let mut earlier = continuations.get(*id);
        while let Some(id) = earlier {
            if continues.iter().any(|session| &session.id == id) {
                break;
            }
            let Some(transcript) = transcripts.get(id) else {
                break;
            };
            continues.insert(
                0,
                Continued {
                    id: id.clone(),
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
                created: metadata.created.map(to_millis),
                last_activity: to_millis(
                    Timestamp::try_from(metadata.modified).unwrap_or_default(),
                ),
                size: metadata.size,
            },
            first_prompt: metadata.first_prompt.clone(),
            transcript: transcript.to_path_buf(),
            continues,
        };
        let record = projects.entry(project).or_insert_with(|| Project {
            path: project.to_owned(),
            sessions: Vec::new(),
            continued: Vec::new(),
        });
        if continued_in.contains_key(id) {
            record.continued.push(session);
        } else {
            record.sessions.push(session);
        }
    }

    let mut projects: Vec<Project> = projects.into_values().collect();
    for project in &mut projects {
        project
            .sessions
            .sort_by_key(|session| Reverse(session.row.last_activity));
    }
    projects
}

/// Timestamps print with milliseconds, so they compare at that precision too
fn to_millis(timestamp: Timestamp) -> Timestamp {
    Timestamp::from_millisecond(timestamp.as_millisecond()).unwrap_or(timestamp)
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

/// Continuing session ID → ID of the session it continues. Resuming a
/// compacted session can move it to a new transcript that repeats the
/// compaction. The old transcript then ends with a `continued-in` entry naming
/// the new session. Only the tail is searched, so a link is missed if the old
/// session ran on long after it.
fn continuations(transcripts: &IndexMap<String, PathBuf>) -> IndexMap<String, String> {
    let paths: Vec<(&String, &PathBuf)> = transcripts.iter().collect();
    let found = parallel::map(&paths, |(id, transcript)| {
        continued_in(transcript).map(|next| (next, (*id).clone()))
    });
    found.into_iter().flatten().collect()
}

/// The session that a transcript's last `continued-in` entry names
fn continued_in(transcript: &Path) -> Option<String> {
    let mut file = File::open(transcript).ok()?;
    let start = file.metadata().ok()?.len().saturating_sub(TAIL_BYTES);
    let text = metadata::read_text(&mut file, start).ok()?;
    // A cut first line is not JSON
    let line = text
        .split('\n')
        .skip(usize::from(start > 0))
        .filter(|line| line.contains("\"type\":\"continued-in\""))
        .last()?;
    let record = Record::parse(line.as_bytes())?;
    record
        .fields()
        .str("continuedInSessionId")
        .map(str::to_owned)
}
