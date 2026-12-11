//! The comparison run: two CLIs on a snapshot of your own sessions, compared
//! byte for byte. Run it with `mise run compare`, which compares the Rust build
//! with the published agses 0.3.1. It reads real sessions, so it never runs in
//! the gate or in CI, and nothing it writes is committed.
//!
//! - `AGSES_COMPARE_A` and `AGSES_COMPARE_B` name the two CLIs. B defaults to
//!   the Rust build.
//! - The snapshot is an APFS clone of the `projects` directory of
//!   `CLAUDE_CONFIG_DIR`, or of `~/.claude`, so sessions that change during the
//!   run cannot cause a difference.
//! - The report and the output of each difference go to `.cache/compare/`.
//!
//! Known differences from 0.3.1 show here too. `tests/DIFFERENCES.md` lists
//! them.

mod support;

use std::collections::BTreeSet;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use support::Output;

/// Literal and regex queries for `search --all`, with a non-ASCII one
const QUERIES: &[&[&str]] = &[
    &[
        "search",
        "custom-title",
        "--all",
        "--subagents",
        "--format",
        "json",
    ],
    &["search", "naïve", "--all"],
    &[
        "search",
        "fix(es|ed) the",
        "--all",
        "--regex",
        "--format",
        "json",
    ],
];
/// One session or subagent in this many gets the sampled cases
const SAMPLE: usize = 10;

struct Case {
    args: Vec<String>,
    limit: Duration,
}

impl Case {
    fn new(args: &[&str], limit: u64) -> Self {
        Self {
            args: args.iter().map(|&arg| arg.to_owned()).collect(),
            limit: Duration::from_secs(limit),
        }
    }
}

#[test]
#[ignore = "local only: reads your real sessions"]
fn real_sessions() {
    let a = PathBuf::from(
        env::var_os("AGSES_COMPARE_A").expect("Set AGSES_COMPARE_A, or run: mise run compare"),
    );
    let b = env::var_os("AGSES_COMPARE_B")
        .map_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_agses")), PathBuf::from);
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join(".cache/compare");
    let snapshot = snapshot(&out);
    let cases = cases(&snapshot);
    eprintln!("Comparing {} cases on {}", cases.len(), snapshot.display());

    let home = env::var("HOME").unwrap();
    let path = env::var("PATH").unwrap_or_default();
    let root = snapshot.to_str().unwrap();
    let env = [
        ("HOME", home.as_str()),
        ("CLAUDE_CONFIG_DIR", root),
        ("COLUMNS", "120"),
        ("TZ", "UTC"),
        ("LANG", "en_US.UTF-8"),
        ("PATH", path.as_str()),
        ("BUN_RUNTIME_TRANSPILER_CACHE_PATH", "0"),
    ];

    let next = AtomicUsize::new(0);
    let differences = Mutex::new(Vec::new());
    let workers = thread::available_parallelism().map_or(4, usize::from);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(case) = cases.get(index) else { break };
                    let args: Vec<&str> = case.args.iter().map(String::as_str).collect();
                    let left = support::run(&a, &args, &env, &snapshot, case.limit);
                    let right = support::run(&b, &args, &env, &snapshot, case.limit);
                    if !same(&left, &right) {
                        differences.lock().unwrap().push((index, left, right));
                    }
                    if (index + 1).is_multiple_of(500) {
                        eprintln!("{} of {} cases run", index + 1, cases.len());
                    }
                }
            });
        }
    });

    let mut differences = differences.into_inner().unwrap();
    differences.sort_by_key(|(index, _, _)| *index);
    let report = report(&out, &a, &b, &cases, &differences);
    assert!(
        differences.is_empty(),
        "{} of {} cases differ. Report: {}",
        differences.len(),
        cases.len(),
        report.display()
    );
    eprintln!("All {} cases match", cases.len());
}

/// A fresh clone of the config directory's `projects`, which is all 0.3 reads
fn snapshot(out: &Path) -> PathBuf {
    let config = env::var_os("CLAUDE_CONFIG_DIR").map_or_else(
        || Path::new(&env::var_os("HOME").unwrap()).join(".claude"),
        PathBuf::from,
    );
    let snapshot = out.join("snapshot");
    let _ = fs::remove_dir_all(out);
    fs::create_dir_all(&snapshot).unwrap();
    // -c clones on APFS, so the copy is instant and takes no space until the
    // sessions change. -p keeps the mtimes that order sessions.
    let clone = if cfg!(target_os = "macos") {
        "-cRp"
    } else {
        "-Rp"
    };
    // Through a link, cp would copy the link and the run would read live data
    let projects = config.join("projects").canonicalize().unwrap();
    let status = Command::new("cp")
        .args([
            clone,
            &projects.to_string_lossy(),
            &snapshot.join("projects").to_string_lossy(),
        ])
        .status()
        .unwrap();
    assert!(status.success(), "Cannot copy {}", config.display());
    snapshot.canonicalize().unwrap()
}

/// Listings, the outline of every session, and a sample of the rest
fn cases(snapshot: &Path) -> Vec<Case> {
    let mut cases = vec![
        Case::new(&["projects"], 120),
        Case::new(&["projects", "--format", "json"], 120),
        Case::new(&["sessions", "--all", "--size", "--format", "json"], 120),
    ];
    for query in QUERIES {
        cases.push(Case::new(query, 900));
    }

    let mut sessions = Vec::new();
    for project in sorted_entries(&snapshot.join("projects")) {
        for file in sorted_entries(&project) {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            if let Some(id) = name.strip_suffix(".jsonl") {
                sessions.push((id.to_owned(), project.join(id)));
            }
        }
    }

    let mut agents: usize = 0;
    for (number, (id, directory)) in sessions.iter().enumerate() {
        let id = id.as_str();
        cases.push(Case::new(&["outline", id], 120));
        cases.push(Case::new(
            &["outline", id, "--extra", "--format", "json"],
            120,
        ));
        if number.is_multiple_of(SAMPLE) {
            cases.push(Case::new(&["read", id, "--last", "20"], 120));
            cases.push(Case::new(
                &["read", id, "--first", "10", "--extra", "--format", "json"],
                120,
            ));
            cases.push(Case::new(&["read", id, "--tokens", "4000"], 120));
        }

        let subagents = directory.join("subagents");
        for file in sorted_entries(&subagents) {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let Some(agent) = name
                .strip_prefix("agent-")
                .and_then(|name| name.strip_suffix(".jsonl"))
            else {
                continue;
            };
            if agents.is_multiple_of(SAMPLE) {
                cases.push(Case::new(&["outline", id, "--subagent", agent], 120));
            }
            agents += 1;
        }

        // A run keeps a snapshot, a journal directory, or both
        let mut runs = BTreeSet::new();
        for path in sorted_entries(&subagents.join("workflows")) {
            runs.insert(path.file_name().unwrap().to_string_lossy().into_owned());
        }
        for path in sorted_entries(&directory.join("workflows")) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if let Some(run) = name.strip_suffix(".json") {
                runs.insert(run.to_owned());
            }
        }
        if !runs.is_empty() {
            cases.push(Case::new(&["workflows", id], 120));
        }
        for run in runs {
            cases.push(Case::new(&["workflows", id, "--run", &run], 120));
        }
    }
    cases
}

fn sorted_entries(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries.map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    paths
}

/// Equal output from two runs that both finished. A run that timed out or
/// ended by a signal proves nothing, so it counts as a difference.
fn same(left: &Output, right: &Output) -> bool {
    let finished = |output: &Output| !output.timed_out && output.code.is_some();
    finished(left)
        && finished(right)
        && left.code == right.code
        && left.stdout == right.stdout
        && left.stderr == right.stderr
}

/// Writes the summary and each difference's two outputs, for `diff -u`
fn report(
    out: &Path,
    a: &Path,
    b: &Path,
    cases: &[Case],
    differences: &[(usize, Output, Output)],
) -> PathBuf {
    let directory = out.join("differences");
    fs::create_dir_all(&directory).unwrap();
    let mut text = format!(
        "A: {}\nB: {}\n{} cases, {} differ\n",
        a.display(),
        b.display(),
        cases.len(),
        differences.len()
    );
    for (index, left, right) in differences {
        let args: Vec<&str> = cases[*index].args.iter().map(String::as_str).collect();
        let command = support::command_line(&args);
        let render = |output: &Output| {
            support::render(
                &command,
                output,
                &[("stdout", &output.stdout), ("stderr", &output.stderr)],
            )
        };
        let (left, right) = (render(left), render(right));
        let a_path = directory.join(format!("{index}.a.txt"));
        let b_path = directory.join(format!("{index}.b.txt"));
        fs::write(&a_path, &left).unwrap();
        fs::write(&b_path, &right).unwrap();
        write!(
            text,
            "\n$ {command}\n{}\ndiff -u {} {}\n",
            support::first_difference(&left, &right),
            a_path.display(),
            b_path.display()
        )
        .unwrap();
    }
    let report = out.join("report.txt");
    fs::write(&report, text).unwrap();
    report
}
