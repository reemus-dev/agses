//! What the black-box tests share: running a CLI under a time limit, writing
//! down what it did, and showing where two runs part.

use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub struct Output {
    /// Absent when a signal ended the process, such as the kill at the limit
    pub code: Option<i32>,
    pub timed_out: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `program` with only the given variables, and kills it at `limit`
pub fn run(
    program: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    cwd: &Path,
    limit: Duration,
) -> Output {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .envs(env.iter().copied())
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("Cannot start {}: {error}", program.display()));
    // Read both pipes while waiting, so a full pipe cannot stall the child
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());

    let deadline = Instant::now() + limit;
    let (status, timed_out) = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break (status, false);
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            break (child.wait().unwrap(), true);
        }
        thread::sleep(Duration::from_millis(5));
    };
    Output {
        code: status.code(),
        timed_out,
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            pipe.read_to_end(&mut bytes).unwrap();
        }
        bytes
    })
}

/// The first line where `actual` departs from `expected`, with its number
pub fn first_difference(expected: &[u8], actual: &[u8]) -> String {
    let expected = String::from_utf8_lossy(expected);
    let actual = String::from_utf8_lossy(actual);
    let mut expected_lines = expected.split_inclusive('\n');
    let mut actual_lines = actual.split_inclusive('\n');
    let mut number = 1;
    loop {
        match (expected_lines.next(), actual_lines.next()) {
            (Some(left), Some(right)) if left == right => number += 1,
            (None, None) => return "no difference".to_owned(),
            (left, right) => {
                let show = |line: Option<&str>| {
                    line.map_or("(end)".to_owned(), |line| format!("{line:?}"))
                };
                return format!(
                    "line {number}\n  expected: {}\n  actual:   {}",
                    show(left),
                    show(right)
                );
            }
        }
    }
}

/// A run as text: the command, how it ended, then each non-empty section.
/// Each section header gives its length, so one stream cannot pass for
/// another. Sections keep their bytes, and a missing final newline shows as a
/// note.
pub fn render(command: &str, output: &Output, sections: &[(&str, &[u8])]) -> Vec<u8> {
    let mut text = Vec::new();
    writeln!(text, "$ {command}").unwrap();
    match (output.timed_out, output.code) {
        (true, _) => writeln!(text, "timed out").unwrap(),
        (false, Some(code)) => writeln!(text, "exit {code}").unwrap(),
        (false, None) => writeln!(text, "ended by a signal").unwrap(),
    }
    for (name, bytes) in sections.iter().filter(|(_, bytes)| !bytes.is_empty()) {
        writeln!(text, "--- {name}: {} bytes", bytes.len()).unwrap();
        text.extend_from_slice(bytes);
        if !bytes.ends_with(b"\n") {
            text.extend_from_slice(b"\n\\ No newline at end\n");
        }
    }
    text
}

/// `agses` and its arguments, quoted for a POSIX shell where needed
pub fn command_line(args: &[&str]) -> String {
    let mut line = "agses".to_owned();
    for arg in args {
        let plain = !arg.is_empty()
            && arg
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_./:=@%+,".contains(&byte));
        line.push(' ');
        if plain {
            line.push_str(arg);
        } else {
            line.push('\'');
            line.push_str(&arg.replace('\'', r"'\''"));
            line.push('\'');
        }
    }
    line
}
