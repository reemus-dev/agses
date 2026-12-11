//! Golden cases: the CLI on the fixture sessions in `tests/fixtures`, compared
//! byte for byte with `tests/expected`, which the published agses 0.3.1
//! recorded. A case that a row of `tests/DIFFERENCES.md` changes holds the
//! Rust build's output instead.
//!
//! - `mise run golden:record` records every case again from 0.3.1, those
//!   cases included.
//! - `AGSES_GOLDEN_CLI=<path>` checks another CLI, such as 0.3.1 itself,
//!   against the recordings.
//! - A `pending` group waits for the port and runs only with
//!   `--include-ignored`. Mark it `ported` once it passes.
//!
//! Each case runs on its own copy of the fixtures, so `rename` writes to a copy.
//! The recording shows any file the command changed. The copy replaces
//! `@ROOT@` in the fixtures with its own path, so a case can start inside a
//! fixture project, given as `in "dir"`. `config "dir"` picks another store
//! in the copy, such as `cwd`, which holds such a project.

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use support::Output;

const LIMIT: Duration = Duration::from_secs(30);
/// What 0.3 uses when stdout is not a terminal and `COLUMNS` is unset
const DEFAULT_COLUMNS: u16 = 120;

// ─── Cases ──────────────────────────────────────────────────────────────────

/// Defines each group as a module of tests, and `CASES` as their recordings
macro_rules! golden {
    ($($state:ident $group:ident {
        $($(#[$doc:meta])* $name:ident: [$($arg:expr),*]
            $(columns $columns:literal)? $(config $config:literal)? $(in $cwd:literal)?;)*
    })*) => {
        /// Every case, as its recording's path under `tests/expected`
        const CASES: &[&str] = &[$($(concat!(stringify!($group), "/", stringify!($name)),)*)*];

        $(mod $group {
            #[allow(unused_imports, reason = "a group need not use every fixture")]
            use super::*;
            $(golden!(@case $state $group $name
                [$($arg),*] [$($columns)?] [$($config)?] [$($cwd)?]);)*
        })*
    };
    (@case pending $($rest:tt)*) => {
        golden!(@test #[ignore = "pending the port"] $($rest)*);
    };
    (@case ported $($rest:tt)*) => {
        golden!(@test $($rest)*);
    };
    (@test $(#[$ignore:meta])? $group:ident $name:ident
        [$($arg:expr),*] [$($columns:literal)?] [$($config:literal)?] [$($cwd:literal)?]) => {
        #[test]
        $(#[$ignore])?
        fn $name() {
            crate::case(
                concat!(stringify!($group), "/", stringify!($name)),
                &[$($arg),*],
                Options {
                    columns: None$(.or(Some($columns)))?,
                    config: None$(.or(Some($config)))?,
                    cwd: None$(.or(Some($cwd)))?,
                },
            );
        }
    };
}

const THREAD: &str = "a0000000-0000-4000-8000-000000000001";
const COMPACTIONS: &str = "a0000000-0000-4000-8000-000000000002";
const CONTINUED: &str = "a0000000-0000-4000-8000-000000000003";
const CONTINUING: &str = "a0000000-0000-4000-8000-000000000004";
const DELEGATION: &str = "a0000000-0000-4000-8000-000000000005";
const WORKFLOWS: &str = "a0000000-0000-4000-8000-000000000006";
const UNNAMED: &str = "b0000000-0000-4000-8000-000000000003";
const LARGE_FIRST_ENTRY: &str = "b0000000-0000-4000-8000-000000000004";
const MOVED_CONTINUING: &str = "b0000000-0000-4000-8000-000000000005";
const NON_ASCII: &str = "b0000000-0000-4000-8000-000000000006";
const MOVED: &str = "c0000000-0000-4000-8000-000000000001";

const SPAWNED_AGENT: &str = "a0000000000000005";
const FORKED_AGENT: &str = "a0000000000000006";
const WORKFLOW_AGENT: &str = "a0000000000000007";
const CONTINUED_AGENT: &str = "a0000000000000003";
const RUN: &str = "wf_fixture-001";

golden! {
    ported discovery {
        bare: [];
        projects: ["projects"];
        projects_narrow: ["projects"] columns 50;
        projects_json: ["projects", "--format", "json"];
        sessions_all: ["sessions", "--all"];
        sessions_all_size: ["sessions", "--all", "--size"];
        sessions_all_limit: ["sessions", "--all", "--limit", "3"];
        sessions_all_json: ["sessions", "--all", "--format", "json"];
        sessions_project: ["sessions", "--project", "beta"];
        sessions_project_path: ["sessions", "-p", "/work/alpha"];
        sessions_project_narrow: ["sessions", "--project", "beta"] columns 80;
        sessions_project_tight: ["sessions", "--project", "beta"] columns 30;
        sessions_project_json: ["sessions", "--project", "beta", "--format", "json"];
        sessions_project_ambiguous: ["sessions", "-p", "work"];
        sessions_project_unknown: ["sessions", "-p", "nowhere"];
        sessions_without_project: ["sessions"];
        sessions_project_and_all: ["sessions", "--project", "beta", "--all"];
        sessions_limit_zero: ["sessions", "--all", "--limit", "0"];
        sessions_from_project: [] config "cwd" in "delta/sub";
    }

    ported threads {
        lookup_hex_id: ["outline", "6ccb21624a5100"];
        lookup_unique_prefix: ["outline", "c0000000"];
        lookup_ambiguous_prefix: ["outline", "a0000000"];
        lookup_name: ["outline", "renamed SESSION"];
        lookup_path: ["outline", "~/projects/-work-beta/b0000000-0000-4000-8000-000000000001.jsonl"];
        lookup_unknown: ["outline", "nowhere"];
        lookup_hidden_continued: ["outline", CONTINUED];
        lookup_moved: ["outline", MOVED, "--project", "beta"];
        lookup_latest_in_project: ["outline", "--project", "alpha"];
        lookup_latest_from_project: ["outline"] config "cwd" in "delta/sub";
        lookup_ambiguous_in_project: ["outline", "d0000000"] config "cwd" in "delta";
        lookup_beyond_project: ["outline", "epsilon fixture"] config "cwd" in "delta";
        outline_thread: ["outline", THREAD];
        outline_thread_extra: ["outline", THREAD, "--extra"];
        outline_thread_no_tools: ["outline", THREAD, "--no-tools"];
        outline_thread_first: ["outline", THREAD, "--first", "3"];
        outline_thread_last: ["outline", THREAD, "--last", "2"];
        outline_thread_json: ["outline", THREAD, "--format", "json"];
        outline_thread_extra_json: ["outline", THREAD, "--extra", "--format", "json"];
        outline_compactions: ["outline", COMPACTIONS];
        outline_compactions_extra: ["outline", COMPACTIONS, "--extra"];
        outline_continuing: ["outline", CONTINUING];
        outline_moved_continuing: ["outline", MOVED_CONTINUING];
        outline_non_ascii: ["outline", NON_ASCII];
        outline_large_first_entry: ["outline", LARGE_FIRST_ENTRY];
        outline_unnamed: ["outline", UNNAMED];
        read_thread: ["read", THREAD];
        read_thread_extra: ["read", THREAD, "--extra"];
        read_thread_no_tools: ["read", THREAD, "--no-tools"];
        read_thread_json: ["read", THREAD, "--format", "json"];
        read_thread_extra_json: ["read", THREAD, "--extra", "--format", "json"];
        read_thread_role_user: ["read", THREAD, "--role", "user"];
        read_thread_role_assistant: ["read", THREAD, "--role", "assistant"];
        read_thread_first: ["read", THREAD, "--first", "2"];
        read_thread_last: ["read", THREAD, "--last", "2"];
        read_entry_message: ["read", THREAD, "--entry", "1"];
        read_entry_tool: ["read", THREAD, "--entry", "5"];
        read_entry_failed_tool: ["read", THREAD, "--entry", "6"];
        read_entry_extra: ["read", THREAD, "--entry", "3"];
        read_entry_queued: ["read", THREAD, "--entry", "7"];
        read_entry_json: ["read", THREAD, "--entry", "5", "--format", "json"];
        read_entry_missing: ["read", THREAD, "--entry", "99"];
        read_compactions: ["read", COMPACTIONS];
        read_compactions_extra_json: ["read", COMPACTIONS, "--extra", "--format", "json"];
        read_continuing: ["read", CONTINUING];
        read_large_first_entry_json: ["read", LARGE_FIRST_ENTRY, "--format", "json"];
        read_non_ascii: ["read", NON_ASCII];
        read_non_ascii_json: ["read", NON_ASCII, "--format", "json"];
        // The budget counts UTF-16 units, so these four sit on its edges
        read_tokens_29: ["read", NON_ASCII, "--tokens", "29"];
        read_tokens_30: ["read", NON_ASCII, "--tokens", "30"];
        read_tokens_66: ["read", NON_ASCII, "--tokens", "66"];
        read_tokens_67: ["read", NON_ASCII, "--tokens", "67"];
        read_tokens_json: ["read", NON_ASCII, "--tokens", "30", "--format", "json"];
    }

    ported children {
        outline_delegation: ["outline", DELEGATION];
        outline_delegation_json: ["outline", DELEGATION, "--format", "json"];
        outline_subagent_by_ref: ["outline", DELEGATION, "--subagent", "2"];
        outline_subagent_by_id: ["outline", DELEGATION, "--subagent", SPAWNED_AGENT];
        outline_subagent_json: ["outline", DELEGATION, "--subagent", SPAWNED_AGENT, "--format", "json"];
        outline_subagent_ambiguous: ["outline", DELEGATION, "--subagent", "a00000000000000"];
        outline_subagent_unknown: ["outline", DELEGATION, "--subagent", "nobody"];
        outline_fork: ["outline", DELEGATION, "--subagent", "3"];
        outline_workflow_agent: ["outline", DELEGATION, "--subagent", WORKFLOW_AGENT];
        outline_continued_agent: ["outline", CONTINUING, "--subagent", CONTINUED_AGENT];
        read_subagent: ["read", DELEGATION, "--subagent", SPAWNED_AGENT];
        read_subagent_json: ["read", DELEGATION, "--subagent", SPAWNED_AGENT, "--format", "json"];
        read_subagent_entry: ["read", DELEGATION, "--subagent", "2", "--entry", "2"];
        read_fork: ["read", DELEGATION, "--subagent", FORKED_AGENT];
        workflows: ["workflows", DELEGATION];
        workflows_json: ["workflows", DELEGATION, "--format", "json"];
        workflows_run_by_id: ["workflows", DELEGATION, "--run", RUN];
        workflows_run_by_prefix: ["workflows", DELEGATION, "--run", "fixture"];
        workflows_run_by_ref: ["workflows", DELEGATION, "--run", "4"];
        workflows_run_json: ["workflows", DELEGATION, "--run", RUN, "--format", "json"];
        workflows_run_unknown: ["workflows", DELEGATION, "--run", "wf_nowhere"];
        workflows_none: ["workflows", THREAD];
        // A resumed run whose snapshot describes the first launch, a killed run
        // and a message from one of its agents
        outline_workflows: ["outline", WORKFLOWS];
        outline_workflows_json: ["outline", WORKFLOWS, "--format", "json"];
        read_agent_message: ["read", WORKFLOWS, "--entry", "9"];
        workflows_resumed: ["workflows", WORKFLOWS];
        workflows_resumed_json: ["workflows", WORKFLOWS, "--format", "json"];
        workflows_run_by_resume_ref: ["workflows", WORKFLOWS, "--run", "5"];
        workflows_run_by_notice_ref: ["workflows", WORKFLOWS, "--run", "6"];
        workflows_run_resumed_json: ["workflows", WORKFLOWS, "--run", "resume", "--format", "json"];
        workflows_run_killed: ["workflows", WORKFLOWS, "--run", "wf_killed"];
        workflows_run_killed_json: ["workflows", WORKFLOWS, "--run", "killed", "--format", "json"];
        workflows_run_ambiguous: ["workflows", WORKFLOWS, "--run", "wf_"];
        workflows_run_ref_without_run: ["workflows", WORKFLOWS, "--run", "1"];
    }

    ported search {
        search_all: ["search", "Before the compactions", "--all"];
        search_all_json: ["search", "Before the compactions", "--all", "--format", "json"];
        search_project: ["search", "Answer one", "--project", "alpha"];
        search_other_project: ["search", "Answer one", "--project", "beta"];
        search_without_project: ["search", "Answer one"];
        search_abandoned: ["search", "Abandoned", "--all"];
        search_continued: ["search", "Old history prompt", "--all"];
        search_subagent_text: ["search", "Spawned answer", "--all"];
        search_subagents: ["search", "Spawned answer", "--all", "--subagents"];
        search_subagents_json: ["search", "Spawned answer", "--all", "--subagents", "--format", "json"];
        search_context: ["search", "Second prompt", "--all", "--context", "1"];
        search_role_user: ["search", "answer", "--all", "--role", "user"];
        search_role_assistant: ["search", "answer", "--all", "--role", "assistant"];
        search_case_sensitive: ["search", "answer one", "--all", "--caseSensitive"];
        search_regex: ["search", "Answer (one|two)", "--all", "--regex"];
        search_regex_json: ["search", "Answer (one|two)", "--all", "--regex", "--format", "json"];
        search_tool_result: ["search", "line one", "--all"];
        search_accent_lowercase: ["search", "école", "--all"];
        search_accent_uppercase: ["search", "CAFÉ", "--all"];
        search_emoji_json: ["search", "🚀", "--all", "--format", "json"];
        search_cjk: ["search", "漢字", "--all"];
        search_from_project: ["search", "Delta"] config "cwd" in "delta";
    }

    ported rename {
        rename_continued: ["rename", CONTINUED, "  Fresh name  "];
        rename_by_hex_id: ["rename", "caeb0cc2201c53", "Notes du café ☕"];
        rename_empty: ["rename", THREAD, "   "];
        rename_unknown: ["rename", "nowhere", "Name"];
    }

    ported errors {
        unknown_option: ["outline", THREAD, "--bogus"];
        missing_value: ["read", THREAD, "--entry"];
        too_many_positionals: ["outline", THREAD, "extra"];
        first_and_last: ["outline", THREAD, "--first", "1", "--last", "1"];
        first_not_positive: ["outline", THREAD, "--first", "0"];
        tokens_not_a_number: ["read", THREAD, "--tokens", "many"];
    }
}

#[test]
fn every_case_has_one_recording() {
    if recording() {
        return;
    }
    let recorded: BTreeSet<PathBuf> = files_under(&expected_dir()).into_iter().collect();
    let cases: BTreeSet<PathBuf> = CASES.iter().map(|case| recording_path(case)).collect();
    let unrecorded: Vec<_> = cases.difference(&recorded).collect();
    let orphaned: Vec<_> = recorded.difference(&cases).collect();
    assert!(
        unrecorded.is_empty() && orphaned.is_empty(),
        "Cases without a recording: {unrecorded:?}\nRecordings without a case: {orphaned:?}"
    );
}

// ─── Running a case ─────────────────────────────────────────────────────────

struct Options {
    columns: Option<u16>,
    /// The config directory, inside the fixture copy
    config: Option<&'static str>,
    /// Where the command starts, inside the fixture copy
    cwd: Option<&'static str>,
}

fn case(name: &str, args: &[&str], options: Options) {
    let cli = cli();
    if recording() {
        check_version(&cli);
    }

    let sandbox = Sandbox::new(name);
    let cwd = sandbox.root.join(options.cwd.unwrap_or_default());
    fs::create_dir_all(&cwd).unwrap();
    let before = sandbox.files();
    let root = sandbox.root.to_str().unwrap();
    let config = sandbox.root.join(options.config.unwrap_or_default());
    let config = config.to_str().unwrap();
    let columns_value = options.columns.unwrap_or(DEFAULT_COLUMNS).to_string();
    let path = env::var("PATH").unwrap_or_default();
    let env = [
        ("HOME", root),
        ("CLAUDE_CONFIG_DIR", config),
        ("COLUMNS", columns_value.as_str()),
        ("TZ", "UTC"),
        ("LANG", "en_US.UTF-8"),
        // 0.3.1 starts through a `bun` shebang. Bun would cache its transpiled
        // source under HOME, the fixture copy.
        ("PATH", path.as_str()),
        ("BUN_RUNTIME_TRANSPILER_CACHE_PATH", "0"),
    ];
    let output = support::run(&cli, args, &env, &cwd, LIMIT);
    let changes = sandbox.changes(&before);
    let actual = render(args, &options, &output, &changes, root);

    let expected_path = expected_dir().join(recording_path(name));
    if recording() {
        assert!(
            !output.timed_out && output.code.is_some(),
            "{name} did not finish, so it was not recorded:\n{}",
            String::from_utf8_lossy(&actual)
        );
        fs::create_dir_all(expected_path.parent().unwrap()).unwrap();
        fs::write(&expected_path, &actual).unwrap();
        return;
    }
    let expected = fs::read(&expected_path)
        .unwrap_or_else(|_| panic!("{name} has no recording. Run: mise run golden:record"));
    if expected != actual {
        let actual_path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("golden")
            .join(format!("{name}.txt"));
        fs::create_dir_all(actual_path.parent().unwrap()).unwrap();
        fs::write(&actual_path, &actual).unwrap();
        panic!(
            "{name} differs from its recording at {}\nCompare: diff -u {} {}",
            support::first_difference(&expected, &actual),
            expected_path.display(),
            actual_path.display()
        );
    }
}

fn cli() -> PathBuf {
    env::var_os("AGSES_GOLDEN_CLI")
        .map_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_agses")), PathBuf::from)
}

fn recording() -> bool {
    env::var_os("AGSES_GOLDEN_RECORD").is_some()
}

/// Recordings come from the published 0.3.1 alone
fn check_version(cli: &Path) {
    static CHECKED: OnceLock<()> = OnceLock::new();
    CHECKED.get_or_init(|| {
        let path = env::var("PATH").unwrap_or_default();
        let output = support::run(
            cli,
            &["--version"],
            &[("PATH", &path)],
            &env::temp_dir(),
            LIMIT,
        );
        let version = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            version.trim(),
            "0.3.1",
            "Record only from agses 0.3.1, not {}",
            cli.display()
        );
    });
}

/// Where a case's recording lies, under `tests/expected`
fn recording_path(case: &str) -> PathBuf {
    PathBuf::from(format!("{case}.txt"))
}

fn expected_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/expected")
}

// ─── The fixture copy ───────────────────────────────────────────────────────

struct Sandbox {
    root: PathBuf,
}

/// Each file's bytes, and its mtime, which orders sessions
type Files = BTreeMap<PathBuf, (Vec<u8>, SystemTime)>;

impl Sandbox {
    fn new(name: &str) -> Self {
        let root = env::temp_dir().join(format!(
            "agses-golden-{}-{}",
            std::process::id(),
            name.replace('/', "-")
        ));
        let _ = fs::remove_dir_all(&root);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for file in files_under(&fixtures) {
            let target = root.join(&file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(fixtures.join(&file), &target).unwrap();
        }
        // macOS reaches the temp directory through a link. Pass the real path,
        // so the CLI prints the one path that `render` replaces.
        let root = root.canonicalize().unwrap();
        let placeholder = json_escape(root.to_str().unwrap());
        for file in files_under(&root) {
            let path = root.join(file);
            let bytes = fs::read(&path).unwrap();
            let filled = replace(&bytes, b"@ROOT@", placeholder.as_bytes());
            if filled != bytes {
                fs::write(&path, filled).unwrap();
            }
        }
        // After the writes above, which set the mtimes to now
        pin_activity_times(&root);
        Self { root }
    }

    fn files(&self) -> Files {
        files_under(&self.root)
            .into_iter()
            .map(|file| {
                let path = self.root.join(&file);
                // A link stands for its target, which may be a directory
                let bytes = match fs::read_link(&path) {
                    Ok(target) => format!("-> {}", target.display()).into_bytes(),
                    Err(_) => fs::read(&path).unwrap(),
                };
                let mtime = fs::symlink_metadata(&path).unwrap().modified().unwrap();
                (file, (bytes, mtime))
            })
            .collect()
    }

    /// What the command wrote, as text for the recording
    fn changes(&self, before: &Files) -> Vec<u8> {
        let after = self.files();
        let mut text = Vec::new();
        let mut note = |what: &str, file: &Path, bytes: &[u8]| {
            writeln!(text, "{what} {} ({} bytes):", file.display(), bytes.len()).unwrap();
            text.extend_from_slice(bytes);
            if !bytes.ends_with(b"\n") {
                text.push(b'\n');
            }
        };
        for (file, (bytes, mtime)) in &after {
            match before.get(file) {
                None => note("added", file, bytes),
                Some((old, old_mtime)) if old == bytes => {
                    if old_mtime != mtime {
                        note("touched", file, b"");
                    }
                }
                Some((old, _)) if bytes.starts_with(old) => {
                    note("appended to", file, &bytes[old.len()..]);
                }
                Some(_) => note("rewrote", file, bytes),
            }
        }
        for file in before.keys().filter(|file| !after.contains_key(*file)) {
            writeln!(text, "removed {}", file.display()).unwrap();
        }
        text
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A transcript's activity is its mtime, which a checkout does not keep. Set
/// it to the transcript's latest timestamp, as the 0.3 tests do.
fn pin_activity_times(root: &Path) {
    for file in files_under(root) {
        if file
            .extension()
            .is_none_or(|extension| extension != "jsonl")
        {
            continue;
        }
        let path = root.join(file);
        let text = fs::read_to_string(&path).unwrap();
        let latest = text
            .split("\"timestamp\":\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .map(|stamp| stamp.parse::<jiff::Timestamp>().unwrap())
            .max();
        if let Some(latest) = latest {
            let file = fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(SystemTime::try_from(latest).unwrap())
                .unwrap();
        }
    }
}

/// Every file below `root`, relative to it, in a stable order
fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut directories = vec![PathBuf::new()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(root.join(&directory)).unwrap() {
            let entry = entry.unwrap();
            let relative = directory.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                directories.push(relative);
            } else {
                files.push(relative);
            }
        }
    }
    files.sort();
    files
}

// ─── The recording ──────────────────────────────────────────────────────────

/// The case as text, with the fixture copy's path replaced and idle times
/// masked
fn render(
    args: &[&str],
    options: &Options,
    output: &Output,
    changes: &[u8],
    root: &str,
) -> Vec<u8> {
    let cwd = options
        .cwd
        .map(|cwd| format!("cd {cwd} && "))
        .unwrap_or_default();
    let config = options
        .config
        .map(|config| format!("CLAUDE_CONFIG_DIR={config} "))
        .unwrap_or_default();
    let columns = options
        .columns
        .map(|columns| format!("COLUMNS={columns} "))
        .unwrap_or_default();
    let command = format!("{cwd}{config}{columns}{}", support::command_line(args));
    // JSON output escapes the path where it holds a quote or a backslash
    let unroot = |bytes: &[u8]| {
        let bytes = replace(bytes, json_escape(root).as_bytes(), b"[ROOT]");
        replace(&bytes, root.as_bytes(), b"[ROOT]")
    };
    let stdout = mask_idle_times(&unroot(&output.stdout));
    let stderr = unroot(&output.stderr);
    support::render(
        &command,
        output,
        &[("stdout", &stdout), ("stderr", &stderr), ("files", changes)],
    )
}

fn json_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn replace(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        if rest.starts_with(from) {
            result.extend_from_slice(to);
            rest = &rest[from.len()..];
        } else {
            result.push(rest[0]);
            rest = &rest[1..];
        }
    }
    result
}

/// `sessions` counts idle time from now. The fixtures are older than a day, so
/// it prints as days and hours, such as `343d05h`. Mask the digits.
///
/// The mask keeps the value's width, which changes when the fixtures turn 1,000
/// days old, on 2028-09-28. Record again then.
fn mask_idle_times(bytes: &[u8]) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return bytes.to_vec();
    };
    let mask_line = |line: &str| {
        let words: Vec<String> = line
            .split(' ')
            .map(|word| {
                if is_idle_time(word) {
                    word.replace(|char: char| char.is_ascii_digit(), "#")
                } else {
                    word.to_owned()
                }
            })
            .collect();
        words.join(" ")
    };
    let lines: Vec<String> = text.split('\n').map(mask_line).collect();
    lines.join("\n").into_bytes()
}

fn is_idle_time(word: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    word.strip_suffix('h')
        .and_then(|rest| rest.split_once('d'))
        .is_some_and(|(days, hours)| digits(days) && hours.len() == 2 && digits(hours))
}
