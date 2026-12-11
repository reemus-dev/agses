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
| A bad enum value or a missing required argument     | citty's usage text, exit 1                 | clap's error                                                                                |
| Shell completions                                   | `agses complete`, from `@bomb.sh/tab`      | `clap_complete`                                                                             |
| `search --regex` with lookaround or a backreference | JavaScript regular expressions             | An error that says the `regex` crate lacks it                                               |
| `search --regex` with an invalid pattern            | JavaScript's message                       | The `regex` crate's reason                                                                  |
| Other patterns in `search --regex`                  | JavaScript's dialect, without the `u` flag | The `regex` crate's, where `\d`, `\w` and `\b` follow Unicode and `\u{…}` names a character |

The CLI is rewritten in the next step, so the port does not copy citty's text.
Errors that 0.3 writes itself, such as `Error: Unknown option: --bogus`, stay
the same, with exit code 1.

## Damaged transcripts

| Input                                                           | 0.3.1                               | Rust build                              |
| --------------------------------------------------------------- | ----------------------------------- | --------------------------------------- |
| A malformed line (issue #1)                                     | Reading stops, and the rest is lost | The line is skipped and reading goes on |
| Entries whose uuids form a cycle (issue #2)                     | Hangs                               | The walk stops at an entry it has seen  |
| Text after a JSON value on the same line                        | The value is kept                   | The line is skipped                     |
| A lone surrogate escape, such as `\ud800`                       | Kept                                | U+FFFD                                  |
| An integer above 2^53                                           | Rounded                             | Exact up to the u64 range               |
| A number past the f64 range, such as `1e400`                    | Printed as `null`                   | The line is skipped                     |
| Object keys that look like integers                             | Moved before the other keys         | Kept in stored order                    |
| Nesting deeper than 127 levels                                  | Accepted                            | The line is skipped                     |
| A subagent `.meta.json` or a workflow snapshot that is not JSON | The command fails                   | Read as empty                           |

## Text

| Input                                                   | 0.3.1                                      | Rust build                                     |
| ------------------------------------------------------- | ------------------------------------------ | ---------------------------------------------- |
| A first prompt cut at 200 UTF-16 units through an emoji | JSON holds half the pair, such as `\ud83d` | JSON holds U+FFFD, as text output does in both |
