//! One-line previews of tool calls.

use std::env;

use crate::json::Fields;

/// The first of `names` whose value is a string that is not blank
pub fn string_argument<'a>(input: Fields<'a>, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .filter_map(|name| input.str(name))
        .find(|value| !value.trim().is_empty())
}

/// A path under the home directory, written from `~`
pub fn shorten_path(path: &str) -> String {
    let Some(home) = env::home_dir() else {
        return path.to_owned();
    };
    let home = home.to_string_lossy();
    match path.strip_prefix(home.as_ref()) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

pub fn tool_call(name: &str, input: Fields<'_>) -> String {
    let file_path = string_argument(input, &["file_path", "notebook_path", "path"]);
    match name {
        "Read" => {
            return format!(
                "{}{}",
                shorten_path(file_path.unwrap_or("(unknown path)")),
                read_range(input)
            );
        }
        "Grep" | "Glob" => {
            return format!(
                "{} in {}",
                string_argument(input, &["pattern"]).unwrap_or_default(),
                shorten_path(file_path.unwrap_or("."))
            );
        }
        "Agent" | "Task" => {
            let description =
                string_argument(input, &["description", "prompt"]).unwrap_or_default();
            return match string_argument(input, &["subagent_type"]) {
                Some(kind) => format!("[{kind}] {description}"),
                None => description.to_owned(),
            };
        }
        "Workflow" => {
            return match string_argument(input, &["scriptPath"]) {
                Some(script) => shorten_path(script),
                None => string_argument(input, &["name"])
                    .unwrap_or("(inline script)")
                    .to_owned(),
            };
        }
        _ => {}
    }

    let primary = [
        "command",
        "url",
        "query",
        "skill",
        "description",
        "prompt",
        "message",
    ];
    if let Some(primary) = string_argument(input, &primary) {
        return primary.to_owned();
    }
    if let Some(file_path) = file_path {
        return shorten_path(file_path);
    }
    let mut names: Vec<&str> = input.keys().collect();
    if names.is_empty() {
        return "(no arguments)".to_owned();
    }
    names.sort_unstable();
    format!("args: {}", names.join(", "))
}

/// The lines a Read call asks for, such as `:10-29`
fn read_range(input: Fields<'_>) -> String {
    let offset = input.number("offset").map(|offset| offset.get());
    let limit = input.number("limit").map(|limit| limit.get());
    if offset.is_none() && limit.is_none() {
        return String::new();
    }
    let start = offset.unwrap_or(1.0);
    match limit {
        Some(limit) => format!(":{start}-{}", start + limit - 1.0),
        None => format!(":{start}"),
    }
}
