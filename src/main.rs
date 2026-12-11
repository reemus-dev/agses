//! `agses`: find, outline, read and search persisted agent sessions.

mod cli;
mod core;
mod harnesses;
mod json;
mod parallel;

use std::io::{self, BufWriter, ErrorKind, Write as _};
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = match cli::parse() {
        Ok(cli) => cli,
        Err((text, help)) => {
            return if help {
                // A reader that closed early took what it wanted
                let _ = io::stdout().lock().write_all(text.as_bytes());
                ExitCode::SUCCESS
            } else {
                eprint!("{text}");
                ExitCode::FAILURE
            };
        }
    };
    let mut out = BufWriter::new(io::stdout().lock());
    let result = cli::run(cli, &mut out).and_then(|()| out.flush().map_err(cli::Failure::from));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // Output piped into `head` ends when `head` has what it wants
        Err(cli::Failure::Output(error)) if error.kind() == ErrorKind::BrokenPipe => {
            ExitCode::SUCCESS
        }
        Err(failure) => {
            // What reached stdout before the failure stays there
            let _ = out.flush();
            eprintln!("Error: {failure}");
            ExitCode::FAILURE
        }
    }
}
