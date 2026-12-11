# Known differences from agses 0.3.1

The Rust build matches the published 0.3.1 byte for byte, in the golden cases of
`tests/golden.rs` and in `mise run compare` on real sessions, except where this
list says otherwise. A difference that this list does not name is a bug in the
port.

## Command line

| Input                                               | 0.3.1                                      | Rust build                                                                                  |
| --------------------------------------------------- | ------------------------------------------ | ------------------------------------------------------------------------------------------- |
| `agses tokens`                                      | Counts tokens through the Anthropic API    | No such command. Token counting leaves `agses`                                              |
| `--help`, `help COMMAND`, an unknown command        | citty's usage text                         | clap's help                                                                                 |
| A usage error, such as an unknown option            | 0.3's `Error:` line or citty's usage text  | clap's error                                                                                |
| A count above 2^53 − 1, such as `--last`            | An error                                   | Accepted up to 2^64 − 1                                                                     |
| A session path that ends in `.JSONL`                | `No Claude Code session found`             | Read as a name or ID prefix                                                                 |
| Shell completions                                   | `agses complete`, from `@bomb.sh/tab`      | `clap_complete`                                                                             |
| `search --regex` with lookaround or a backreference | JavaScript regular expressions             | An error that says the `regex` crate lacks it                                               |
| `search --regex` with an invalid pattern            | JavaScript's message                       | The `regex` crate's reason                                                                  |
| Other patterns in `search --regex`                  | JavaScript's dialect, without the `u` flag | The `regex` crate's, where `\d`, `\w` and `\b` follow Unicode and `\u{…}` names a character |

The CLI is rewritten in the next step, so the port does not copy 0.3's usage
errors. Errors that 0.3 writes after parsing, such as
`Error: --last must be a positive integer.`, stay the same. Every failure
exits 1.

## Sessions and subagents

| Input                                                                  | 0.3.1                                 | Rust build                                                                                                |
| ---------------------------------------------------------------------- | ------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| A file time within about 122 ns of the next millisecond                | That millisecond, from float rounding | The millisecond the time falls in                                                                         |
| Sessions or projects whose last activity falls in the same millisecond | Folder listing order                  | Newest by exact file time, then by session ID                                                             |
| A session ID in two project folders                                    | The transcript Bun's glob lists first | The transcript written last, then the greater path                                                        |
| A folder whose name starts with `.`                                    | Skipped                               | Read                                                                                                      |
| The order of subagents, such as in `search --subagents`                | Folder listing order                  | The order they started, then by ID. A fork that copies its parent's thread takes that thread's first time |

## Damaged transcripts

| Input                                                           | 0.3.1                                        | Rust build                              |
| --------------------------------------------------------------- | -------------------------------------------- | --------------------------------------- |
| A malformed line (issue #1)                                     | Reading stops, and the rest is lost          | The line is skipped and reading goes on |
| Entries whose uuids form a cycle (issue #2)                     | Hangs                                        | The walk stops at an entry it has seen  |
| Text after a JSON value on the same line                        | The value is kept                            | The line is skipped                     |
| A lone surrogate escape, such as `\ud800`                       | Kept                                         | U+FFFD                                  |
| An integer above 2^53                                           | Rounded                                      | Exact up to the u64 range               |
| A number past the f64 range, such as `1e400`                    | Printed as `null`                            | The line is skipped                     |
| Object keys that look like integers                             | Moved before the other keys                  | Kept in stored order                    |
| Nesting deeper than 127 levels                                  | Accepted                                     | The line is skipped                     |
| A subagent `.meta.json` or a workflow snapshot that is not JSON | The command fails                            | Read as empty                           |
| A cut-off `continued-in` entry after a whole one                | The command fails                            | The whole entry links the sessions      |
| `rename` on a transcript whose last line has no newline         | The entry joins that line, and both are lost | A newline goes before the entry         |

## Text

| Input                                                                | 0.3.1                                             | Rust build                  |
| -------------------------------------------------------------------- | ------------------------------------------------- | --------------------------- |
| A first prompt over 200 characters that holds emoji                  | Cut at 200 UTF-16 units, which can split an emoji | Cut at 200 characters       |
| `read --tokens` on text with emoji                                   | A token is 4 UTF-16 units                         | A token is 4 characters     |
| An outline label with wide characters                                | Padded by UTF-16 units                            | Padded by display width     |
| `workflows` tokens in millions that end in a half, such as 2,675,000 | Rounded from the float, so `2.67M`                | Rounded half up, so `2.68M` |
