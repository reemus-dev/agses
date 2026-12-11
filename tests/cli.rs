//! What the CLI promises, checked by running it on a fresh copy of a fixture
//! store in `tests/fixtures`. `test/fixtures.ts` writes the stores.
//!
//! Every command except a successful `rename` must leave the store as it was,
//! byte for byte, so the runner checks that on each call.
#![expect(
    clippy::disallowed_types,
    clippy::disallowed_methods,
    reason = "the tests parse the CLI's own JSON output, not store data"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};
use std::{env, fs, thread};

use serde_json::{Value, json};

const THREAD: &str = "a0000000-0000-4000-8000-000000000001";
const COMPACTIONS: &str = "a0000000-0000-4000-8000-000000000002";
const CONTINUED: &str = "a0000000-0000-4000-8000-000000000003";
const CONTINUING: &str = "a0000000-0000-4000-8000-000000000004";
const DELEGATION: &str = "a0000000-0000-4000-8000-000000000005";
const WORKFLOWS: &str = "a0000000-0000-4000-8000-000000000006";
const RENAMED: &str = "b0000000-0000-4000-8000-000000000001";
const AUTO_NAMED: &str = "b0000000-0000-4000-8000-000000000002";
const UNNAMED: &str = "b0000000-0000-4000-8000-000000000003";
const LARGE_FIRST_ENTRY: &str = "b0000000-0000-4000-8000-000000000004";
const MOVED_CONTINUING: &str = "b0000000-0000-4000-8000-000000000005";
const NON_ASCII: &str = "b0000000-0000-4000-8000-000000000006";
const MOVED: &str = "c0000000-0000-4000-8000-000000000001";
const FIRST_TIE: &str = "f0000000-0000-4000-8000-000000000001";
const SECOND_TIE: &str = "f0000000-0000-4000-8000-000000000002";
const THIRD_TIE: &str = "f0000000-0000-4000-8000-000000000003";

const MALFORMED_LINE: &str = "90000000-0000-4000-8000-000000000001";
const TRUNCATED: &str = "90000000-0000-4000-8000-000000000002";
const OPEN_LAST_LINE: &str = "90000000-0000-4000-8000-000000000003";
const REPEATED_UUID: &str = "90000000-0000-4000-8000-000000000004";
const LOOP: &str = "90000000-0000-4000-8000-000000000005";

const SPAWNED_AGENT: &str = "a0000000000000005";
const FORKED_AGENT: &str = "a0000000000000006";
const WORKFLOW_AGENT: &str = "a0000000000000007";
const CONTINUED_AGENT: &str = "a0000000000000003";
/// A fork that started first, though its ID sorts last
const CONTEXT_FORK_AGENT: &str = "a0000000000000013";

// ─── Discovery ──────────────────────────────────────────────────────────────

#[test]
fn groups_sessions_into_projects_by_recorded_cwd_newest_first() {
    let store = Store::main();
    let projects = store.json(&["projects"]);
    let projects: Vec<(&str, u64)> = list(&projects["projects"])
        .iter()
        .map(|project| {
            (
                text(&project["project"]),
                project["sessions"].as_u64().unwrap(),
            )
        })
        .collect();
    // Each project's newest session ties with the other's, so their IDs order
    // the projects
    assert_eq!(projects, [("/work/beta", 8), ("/work/alpha", 6)]);

    let sessions = store.json(&["sessions", "--all"]);
    let sessions: Vec<(&str, &str)> = list(&sessions["sessions"])
        .iter()
        .map(|session| (text(&session["id"]), text(&session["project"])))
        .collect();
    assert_eq!(
        sessions,
        [
            // Tied on their last activity, so ordered by ID across projects
            (FIRST_TIE, "/work/beta"),
            (SECOND_TIE, "/work/alpha"),
            (THIRD_TIE, "/work/beta"),
            (WORKFLOWS, "/work/alpha"),
            (DELEGATION, "/work/alpha"),
            (CONTINUING, "/work/alpha"),
            (COMPACTIONS, "/work/alpha"),
            (THREAD, "/work/alpha"),
            (NON_ASCII, "/work/beta"),
            (MOVED_CONTINUING, "/work/beta"),
            // Its cwd first appears beyond the first 64 KB, behind a pasted image
            (LARGE_FIRST_ENTRY, "/work/beta"),
            (UNNAMED, "/work/beta"),
            (AUTO_NAMED, "/work/beta"),
            (RENAMED, "/work/beta"),
        ]
    );
}

#[test]
fn names_a_session_by_its_rename_else_its_ai_title_else_its_first_prompt() {
    let store = Store::main();
    let sessions = store.json(&["sessions", "--project", "beta"]);
    let name = |id: &str| {
        list(&sessions["sessions"])
            .iter()
            .find(|session| session["id"] == id)
            .map(|session| text(&session["name"]).to_owned())
            .unwrap()
    };
    assert_eq!(name(RENAMED), "Renamed session");
    assert_eq!(name(AUTO_NAMED), "Cache layer explanation");

    let fallback = name(UNNAMED);
    assert!(fallback.starts_with("Unnamed sessions fall back to their first prompt."));
    assert!(!fallback.contains('\n'));
    assert!(fallback.chars().count() <= 201);

    let outline = store.json(&["outline", "renamed SESSION"]);
    assert_eq!(outline["session"]["id"], RENAMED);
}

#[test]
fn hides_a_continued_session_from_lists_but_still_selects_it() {
    let store = Store::main();
    let sessions = store.json(&["sessions", "--all"]);
    assert!(
        list(&sessions["sessions"])
            .iter()
            .all(|session| session["id"] != CONTINUED)
    );

    let outline = store.json(&["outline", CONTINUED]);
    assert_eq!(outline["session"]["id"], CONTINUED);
}

#[test]
fn files_a_session_continued_in_another_project_under_that_project() {
    let store = Store::main();
    let outline = store.json(&["outline", MOVED, "--project", "beta"]);
    assert_eq!(outline["session"]["id"], MOVED);
    assert_eq!(outline["session"]["project"], "/work/beta");
}

#[test]
fn resolves_the_project_from_the_working_directory_then_every_project() {
    let store = Store::copy("cwd").inside("delta/sub");
    let sessions = store.json(&["sessions"]);
    let ids: Vec<&str> = list(&sessions["sessions"])
        .iter()
        .map(|session| text(&session["id"]))
        .collect();
    assert_eq!(
        ids,
        [
            "d0000000-0000-4000-8000-000000000002",
            "d0000000-0000-4000-8000-000000000001"
        ]
    );

    // Without a session, the project's most recently active one
    let latest = store.json(&["outline"]);
    assert_eq!(latest["session"]["name"], "Delta latest");

    // A session the project lacks is looked up in every project
    let elsewhere = store.json(&["outline", "epsilon fixture"]);
    assert_eq!(
        elsewhere["session"]["id"],
        "e0000000-0000-4000-8000-000000000001"
    );
}

// ─── Threads ────────────────────────────────────────────────────────────────

#[test]
fn follow_the_latest_branch_leaving_an_abandoned_one_out() {
    let store = Store::main();
    // A prompt queued while the agent was busy shows once, after the tool
    // calls it waited on
    assert_eq!(
        steps(&outline(&store, &[THREAD])),
        [
            "user: First prompt with a second line",
            "assistant: First answer",
            "user: Second prompt",
            "Read",
            "Bash",
            "user: Queued while busy",
            "assistant: Final answer",
        ]
    );

    let read = store.json(&["read", THREAD, "--extra"]);
    assert!(!read.to_string().to_lowercase().contains("abandoned"));
}

#[test]
fn span_every_compaction() {
    let store = Store::main();
    assert_eq!(
        steps(&outline(&store, &[COMPACTIONS])),
        [
            "user: Before the compactions",
            "assistant: Answer one",
            "compaction: Summary one",
            "user: Between the compactions",
            "assistant: Answer two",
            "compaction: Summary two",
            "user: After the compactions",
            "assistant: Answer three",
        ]
    );
}

#[test]
fn read_a_continued_sessions_history_first_without_repeats() {
    let store = Store::main();
    assert_eq!(
        steps(&outline(&store, &[CONTINUING])),
        [
            "user: Old history prompt",
            "Agent",
            "assistant: Old answer",
            "user: New history prompt",
            "assistant: New answer",
        ]
    );
}

#[test]
fn keep_every_parallel_tool_call_with_its_result() {
    let store = Store::main();
    assert_eq!(
        tool_results(&store, &[THREAD]),
        [
            json!({"name": "Read", "result": {"text": "line one\nline two", "error": false}}),
            json!({"name": "Bash", "result": {"text": "Command failed: make build", "error": true}}),
        ]
    );
    assert_eq!(
        tool_results(&store, &[DELEGATION, "--subagent", SPAWNED_AGENT]),
        [
            json!({"name": "Read", "result": {"text": "spec contents", "error": false}}),
            json!({"name": "Grep", "result": {"text": "No matches", "error": false}}),
        ]
    );
}

// ─── Entry numbers ──────────────────────────────────────────────────────────

#[test]
fn entry_numbers_hold_with_and_without_extras() {
    let store = Store::main();
    let shown = outline(&store, &[THREAD]);
    let all = outline(&store, &[THREAD, "--extra"]);
    assert!(all.len() > shown.len());
    for event in &shown {
        let same = all.iter().find(|other| other["ref"] == event["ref"]);
        assert_eq!(same, Some(event));
    }
}

#[test]
fn read_entry_returns_the_full_event_extras_included() {
    let store = Store::main();
    let all = outline(&store, &[THREAD, "--extra"]);
    let entry = |step: &str| {
        let number = ref_of(&all, step).to_string();
        store.json(&["read", THREAD, "--entry", &number])["event"].clone()
    };

    let prompt = entry("user: First prompt with a second line");
    assert_eq!(prompt["kind"], "message");
    assert_eq!(prompt["role"], "user");
    assert_eq!(prompt["text"], "First prompt\nwith a second line");

    let tool = entry("Read");
    assert_eq!(tool["kind"], "tool");
    assert_eq!(tool["input"], json!({"file_path": "/work/alpha/notes.md"}));
    assert_eq!(
        tool["result"],
        json!({"text": "line one\nline two", "error": false})
    );

    let extra = entry("(turn_duration)");
    assert_eq!(extra["kind"], "extra");
    assert_eq!(extra["name"], "turn_duration");

    let read = store.json(&["read", THREAD, "--extra"]);
    assert!(!read.to_string().contains("Private reasoning"));
}

#[test]
fn read_tokens_keeps_the_newest_whole_messages_that_fit() {
    let store = Store::main();
    let kept = |budget: &str| -> Vec<u64> {
        let read = store.json(&["read", NON_ASCII, "--tokens", budget]);
        list(&read["events"])
            .iter()
            .map(|event| event["ref"].as_u64().unwrap())
            .collect()
    };
    // A token is four characters of the text `read` prints, rounded up. The
    // first message costs 37 tokens and the second 30. Both hold accented
    // letters, CJK and emoji, which take more bytes and UTF-16 units than
    // characters.
    assert_eq!(kept("66"), [2]);
    assert_eq!(kept("67"), [1, 2]);
}

// ─── Subagents and workflows ────────────────────────────────────────────────

#[test]
fn follow_a_spawned_subagent_two_forks_and_a_workflow_run_from_the_parent() {
    let store = Store::main();
    let parent = outline(&store, &[DELEGATION]);
    let calls: Vec<&Value> = parent
        .iter()
        .filter(|event| event["kind"] == "tool")
        .collect();
    let [context_fork, spawn, fork, workflow] = calls.as_slice() else {
        panic!("Expected four calls, not {calls:?}");
    };
    assert_eq!(context_fork["subagent"], CONTEXT_FORK_AGENT);
    assert_eq!(spawn["subagent"], SPAWNED_AGENT);
    assert_eq!(fork["subagent"], FORKED_AGENT);
    assert_eq!(workflow["workflow"]["runId"], "wf_fixture-001");

    let spawned = store.json(&["outline", DELEGATION, "--subagent", &number(spawn)]);
    assert_eq!(spawned["subagent"]["id"], SPAWNED_AGENT);
    let events = list(&spawned["events"]);
    assert_eq!(
        steps(events),
        [
            "user: Do the spawned task",
            "Read",
            "Grep",
            "assistant: Spawned answer"
        ]
    );
    assert_eq!(events[0]["ref"], 1);

    // A fork's thread starts at its spawning call, whether its transcript
    // points to the parent thread or copies it
    let context_forked = outline(&store, &[DELEGATION, "--subagent", &number(context_fork)]);
    assert_eq!(
        steps(&context_forked),
        [
            "Agent",
            "user: Do the context fork task",
            "assistant: Context fork answer"
        ]
    );
    let forked = outline(&store, &[DELEGATION, "--subagent", &number(fork)]);
    assert_eq!(
        steps(&forked),
        [
            "Agent",
            "user: Do the forked task",
            "assistant: Fork answer"
        ]
    );

    let run = store.json(&["workflows", DELEGATION, "--run", &number(workflow)])["run"].clone();
    assert_eq!(run["runId"], "wf_fixture-001");
    let agents: Vec<&str> = list(&run["phases"])
        .iter()
        .flat_map(|phase| list(&phase["agents"]))
        .map(|agent| text(&agent["id"]))
        .collect();
    assert_eq!(agents, [WORKFLOW_AGENT]);
}

#[test]
fn find_a_subagent_of_the_session_a_continuation_moved_from() {
    let store = Store::main();
    assert_eq!(
        steps(&outline(
            &store,
            &[CONTINUING, "--subagent", CONTINUED_AGENT]
        )),
        [
            "user: Check the old code",
            "assistant: The old code is fine."
        ]
    );
}

// ─── Search ─────────────────────────────────────────────────────────────────

#[test]
fn search_finds_history_across_compactions_and_continuations_not_abandoned_branches() {
    let store = Store::main();
    assert_eq!(
        matches(&store, &["Before the compactions", "--all"]),
        [json!([COMPACTIONS, null])]
    );
    assert_eq!(
        matches(&store, &["Old history prompt", "--all"]),
        [json!([CONTINUING, null])]
    );
    assert!(matches(&store, &["Abandoned", "--all"]).is_empty());
}

#[test]
fn search_scopes_to_a_project_and_reaches_subagents_on_request() {
    let store = Store::main();
    assert!(matches(&store, &["Answer one", "--project", "beta"]).is_empty());
    assert_eq!(
        matches(&store, &["Answer one", "--project", "alpha"]),
        [json!([COMPACTIONS, null])]
    );

    assert!(matches(&store, &["Spawned answer", "--all"]).is_empty());
    assert_eq!(
        matches(&store, &["Spawned answer", "--all", "--subagents"]),
        [json!([DELEGATION, SPAWNED_AGENT])]
    );
}

#[test]
fn search_lists_a_sessions_subagent_hits_in_the_order_they_started() {
    let store = Store::main();
    let subagents: Vec<Value> = matches(&store, &["answer", "--all", "--subagents"])
        .into_iter()
        .filter(|found| found[0] == DELEGATION && !found[1].is_null())
        .map(|found| found[1].clone())
        .collect();
    // The first to start is a fork whose transcript opens with a
    // `fork-context-ref` record, which has no time
    assert_eq!(
        subagents,
        [
            CONTEXT_FORK_AGENT,
            SPAWNED_AGENT,
            FORKED_AGENT,
            WORKFLOW_AGENT
        ]
    );
}

#[test]
fn a_search_hit_reads_back_by_its_entry_number() {
    let store = Store::main();
    let search = store.json(&["search", "final answer", "--all"]);
    let [hit] = list(&search["matches"]).as_slice() else {
        panic!("Expected one match: {search}");
    };
    assert_eq!(hit["session"]["id"], THREAD);
    let message = list(&hit["messages"])
        .iter()
        .find(|message| message["match"] == true)
        .unwrap();

    let read = store.json(&["read", THREAD, "--entry", &number(message)]);
    assert_eq!(read["event"]["role"], "assistant");
    assert_eq!(read["event"]["text"], "Final answer");
}

// ─── Rename ─────────────────────────────────────────────────────────────────

#[test]
fn rename_names_a_continued_session_through_the_transcript_continuing_it() {
    let store = Store::main();
    let renamed = store.write(&["rename", CONTINUED, "  Fresh name  "]);
    assert_eq!((renamed.code, renamed.stderr.as_str()), (Some(0), ""));

    let sessions = store.json(&["sessions", "--all"]);
    let continuing = list(&sessions["sessions"])
        .iter()
        .find(|session| session["id"] == CONTINUING)
        .unwrap();
    assert_eq!(continuing["name"], "Fresh name");

    let outline = store.json(&["outline", "fresh name"]);
    assert_eq!(outline["session"]["id"], CONTINUING);
}

#[test]
fn rename_keeps_a_last_line_that_lacks_its_newline() {
    let store = Store::copy("damage");
    let renamed = store.write(&["rename", OPEN_LAST_LINE, "Renamed open line"]);
    assert_eq!((renamed.code, renamed.stderr.as_str()), (Some(0), ""));

    let outline = store.json(&["outline", OPEN_LAST_LINE]);
    assert_eq!(outline["session"]["name"], "Renamed open line");
    assert_eq!(
        steps(list(&outline["events"])),
        [
            "user: Prompt before the open line",
            "assistant: Answer on the open line"
        ]
    );
}

#[test]
fn a_refused_rename_writes_nothing() {
    let store = Store::main();
    // The runner fails the test if either changed the store
    assert_eq!(store.run(&["rename", THREAD, "   "]).code, Some(1));
    assert_eq!(store.run(&["rename", "nowhere", "Name"]).code, Some(1));
}

// ─── Damaged transcripts ────────────────────────────────────────────────────

/// A damaged entry on the thread would cut the thread there: it would start
/// after that entry. Joining the two sides is left for later.
#[test]
fn a_malformed_line_is_skipped_and_reading_goes_on() {
    let store = Store::copy("damage");
    assert_eq!(
        steps(&outline(&store, &[MALFORMED_LINE])),
        [
            "user: Before the malformed line",
            "assistant: Answer before",
            "user: After the malformed line",
            "assistant: Answer after",
        ]
    );
}

#[test]
fn a_field_of_the_wrong_type_reads_as_absent_and_keeps_its_entry() {
    let store = Store::copy("damage");
    let events = outline(&store, &[MALFORMED_LINE]);
    let answer = events
        .iter()
        .find(|event| event["preview"] == "Answer after")
        .unwrap();
    // Its timestamp is a number
    assert!(answer["timestamp"].is_null());
}

#[test]
fn a_truncated_last_line_is_skipped() {
    let store = Store::copy("damage");
    assert_eq!(
        steps(&outline(&store, &[TRUNCATED])),
        [
            "user: Prompt before the cut",
            "assistant: Answer before the cut"
        ]
    );
}

/// The runner fails a command that hangs
#[test]
fn walks_over_entry_links_stop_at_a_repeated_uuid() {
    let store = Store::copy("damage");
    // Two entries off the thread share a uuid, and the second names it as its
    // parent
    assert_eq!(
        steps(&outline(&store, &[REPEATED_UUID, "--extra"])),
        [
            "user: Hello",
            "(output_style)",
            "(output_style)",
            "assistant: Hi"
        ]
    );
    // An entry repeats an earlier uuid under a later entry, so the walk back
    // from the last entry loops
    let looping = steps(&outline(&store, &[LOOP]));
    assert_eq!(
        looping.last().map(String::as_str),
        Some("assistant: Last answer")
    );
    store.json(&["read", LOOP]);
    store.json(&["search", "answer", "--all"]);
}

// ─── Output ─────────────────────────────────────────────────────────────────

/// Most calls pipe into `head`, which closes the pipe once it has its lines
#[test]
fn a_closed_stdout_ends_the_command_with_success() {
    let store = Store::main();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let output = store
        .command(&["sessions", "--all"])
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}

// ─── Reading the output ─────────────────────────────────────────────────────

fn list(value: &Value) -> &Vec<Value> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("Expected an array, not {value}"))
}

fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("Expected a string, not {value}"))
}

/// An event's entry number, as an argument
fn number(event: &Value) -> String {
    event["ref"].as_u64().unwrap().to_string()
}

fn outline(store: &Store, args: &[&str]) -> Vec<Value> {
    let outline = store.json(&[&["outline"], args].concat());
    list(&outline["events"]).clone()
}

/// Each match as its session's ID and its subagent's ID, or null
fn matches(store: &Store, args: &[&str]) -> Vec<Value> {
    let search = store.json(&[&["search"], args].concat());
    list(&search["matches"])
        .iter()
        .map(|found| json!([found["session"]["id"], found["subagent"]["id"]]))
        .collect()
}

fn tool_results(store: &Store, args: &[&str]) -> Vec<Value> {
    let read = store.json(&[&["read"], args].concat());
    list(&read["events"])
        .iter()
        .filter(|event| event["kind"] == "tool")
        .map(|event| json!({"name": event["name"], "result": event["result"]}))
        .collect()
}

/// A thread as readable steps: tools by name, extras by kind in parentheses
fn steps(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .map(|event| {
            let label = text(&event["label"]);
            match text(&event["kind"]) {
                "extra" => format!("({label})"),
                "tool" => label.to_owned(),
                _ => format!("{label}: {}", text(&event["preview"])),
            }
        })
        .collect()
}

fn ref_of(events: &[Value], step: &str) -> u64 {
    let index = steps(events)
        .iter()
        .position(|candidate| candidate == step)
        .unwrap_or_else(|| panic!("No event \"{step}\""));
    events[index]["ref"].as_u64().unwrap()
}

// ─── Running the CLI on a fixture copy ──────────────────────────────────────

/// A command that runs longer has hung
const LIMIT: Duration = Duration::from_secs(30);

/// A fresh copy of one fixture store, which the CLI reads as its config
/// directory and its home
struct Store {
    root: PathBuf,
    /// Where commands start: the copy's root, outside every project, unless
    /// set
    cwd: PathBuf,
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Each file's bytes and modification time
type Files = BTreeMap<PathBuf, (Vec<u8>, SystemTime)>;

impl Store {
    fn main() -> Self {
        Self::copy("")
    }

    /// The store in `tests/fixtures/<name>`. `@ROOT@` in its transcripts
    /// becomes the copy's path, so a project can lie inside the copy.
    fn copy(name: &str) -> Self {
        static COPIES: AtomicUsize = AtomicUsize::new(0);
        let root = env::temp_dir().join(format!(
            "agses-test-{}-{}",
            std::process::id(),
            COPIES.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // macOS reaches the temp directory through a link, and a command
        // started inside the copy sees the real path
        let root = root.canonicalize().unwrap();
        let placeholder = root.to_str().unwrap().replace('\\', "\\\\");

        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        for file in files_under(&source.join("projects")) {
            let target = root.join("projects").join(&file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            let bytes = fs::read(source.join("projects").join(&file)).unwrap();
            fs::write(&target, replace(&bytes, b"@ROOT@", placeholder.as_bytes())).unwrap();
            pin_activity_time(&target);
        }
        Self {
            cwd: root.clone(),
            root,
        }
    }

    /// Commands start in `dir`, inside the copy
    fn inside(mut self, dir: &str) -> Self {
        self.cwd = self.root.join(dir);
        fs::create_dir_all(&self.cwd).unwrap();
        self
    }

    /// A command that succeeds, with its JSON output
    fn json(&self, args: &[&str]) -> Value {
        let run = self.run(&[args, &["--format", "json"]].concat());
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (Some(0), ""),
            "agses {args:?} failed"
        );
        serde_json::from_str(&run.stdout).unwrap_or_else(|error| {
            panic!("agses {args:?} printed no JSON ({error}):\n{}", run.stdout)
        })
    }

    /// A command that must not change the store
    fn run(&self, args: &[&str]) -> Run {
        let before = files(&self.root);
        let run = self.write(args);
        let after = files(&self.root);
        let changed: BTreeSet<_> = before
            .keys()
            .chain(after.keys())
            .filter(|file| before.get(*file) != after.get(*file))
            .collect();
        assert!(changed.is_empty(), "agses {args:?} changed {changed:?}");
        run
    }

    /// A command that may write, such as `rename`
    fn write(&self, args: &[&str]) -> Run {
        let mut child = self
            .command(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Read both pipes while waiting, so a full pipe cannot stall the child
        let stdout = drain(child.stdout.take().unwrap());
        let stderr = drain(child.stderr.take().unwrap());
        let deadline = Instant::now() + LIMIT;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                panic!("agses {args:?} ran past {LIMIT:?}");
            }
            thread::sleep(Duration::from_millis(5));
        };
        Run {
            code: status.code(),
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        }
    }

    /// The CLI on this store, with nothing from the environment that runs the
    /// tests
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agses"));
        command
            .args(args)
            .env_clear()
            .env("HOME", &self.root)
            .env("CLAUDE_CONFIG_DIR", &self.root)
            .current_dir(&self.cwd)
            .stdin(Stdio::null());
        command
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn drain(mut pipe: impl std::io::Read + Send + 'static) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut text = String::new();
        pipe.read_to_string(&mut text).unwrap();
        text
    })
}

/// A session's activity is its transcript's mtime, which a checkout does not
/// keep. Set it to the transcript's latest timestamp.
fn pin_activity_time(path: &Path) {
    if path
        .extension()
        .is_none_or(|extension| extension != "jsonl")
    {
        return;
    }
    let text = fs::read_to_string(path).unwrap();
    let latest = text
        .split("\"timestamp\":\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter_map(|stamp| stamp.parse::<jiff::Timestamp>().ok())
        .max();
    if let Some(latest) = latest {
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::try_from(latest).unwrap())
            .unwrap();
    }
}

fn files(root: &Path) -> Files {
    files_under(root)
        .into_iter()
        .map(|file| {
            let path = root.join(&file);
            let mtime = fs::metadata(&path).unwrap().modified().unwrap();
            (file, (fs::read(&path).unwrap(), mtime))
        })
        .collect()
}

/// Every file below `root`, relative to it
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
    files
}

fn replace(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut result = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(from) {
            result.extend_from_slice(to);
            rest = after;
        } else {
            result.push(rest[0]);
            rest = &rest[1..];
        }
    }
    result
}
