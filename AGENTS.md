# agses

`agses` is a Rust CLI that finds, outlines, reads and searches persisted Claude
Code sessions.

`README.md` holds the user contract. It still documents 0.3.1, the published
TypeScript build, so ignore its Bun install and its `tokens` command, which this
build lacks.

## Where to work

| Area                    | Responsibility                                                              |
| ----------------------- | --------------------------------------------------------------------------- |
| `src/main.rs`           | Entry: the one stdout writer and the exit code                              |
| `src/cli/`              | The command tree, one handler per command, how entries and errors print     |
| `src/core/`             | Session rows, project and session matching, entry filters, tables and JSON  |
| `src/harnesses/claude/` | The Claude Code reader: store, metadata, threads, events, search, workflows |
| `src/json.rs`           | Stored JSON, read line by line through checked accessors                    |
| `src/parallel.rs`       | A bounded worker pool over files, with results in input order               |
| `tests/cli.rs`          | Behaviour tests: the binary on a fresh copy of a fixture store              |
| `test/fixtures.ts`      | The Bun script that writes the fixture stores in `tests/fixtures`           |

## Design constraints

- Only `rename` writes to the Claude Code config directory. It appends one
  `custom-title` entry, as the Agent SDK's `renameSession` does. Everything else
  reads, and the tests fail a command that changes its store.
- Resolve the config directory from `CLAUDE_CONFIG_DIR`, as Claude Code does,
  and fall back to `~/.claude`.
- `src/harnesses/claude/thread.rs` and `metadata.rs` derive from the
  MIT-licensed Claude Agent SDK for Python. Keep their license notice.
- A thread spans every compaction. A session continued in a new transcript reads
  the old transcript first.
- `#N` refs number every event, extras included, so a ref holds with or without
  `--extra`.
- No command uses the network.
- Stored JSON is untrusted. Only `json` parses it, and the rest reads records
  through `json::Fields`, where a field of the wrong type reads as absent. A
  malformed line or a line past the 64 MiB ceiling is skipped. Store data never
  panics the CLI. `Cargo.toml` and `clippy.toml` hold the lints that enforce
  this.
- Every walk over entry links stops at an entry it has seen.
- All output goes through one buffered writer, and a closed stdout ends the
  command with success.

## Development

Install the locked toolchain with `mise install`. `.mise.toml` is the authority
for commands and tool versions. Run the complete gate with:

```sh
mise run check
```

Run from source with `cargo run -- <command>`.

`tests/cli.rs` runs the binary on a fresh copy of a fixture store, with each
transcript's mtime set from its latest timestamp. Each store is a config
directory:

- `tests/fixtures`: the main store.
- `tests/fixtures/cwd`: a project whose recorded cwd lies inside the copy, so a
  test can run inside it.
- `tests/fixtures/damage`: damaged and unusual transcripts.

Point `CLAUDE_CONFIG_DIR` at a store to try a command on it. `test/fixtures.ts`
writes the stores. Change it rather than the transcripts, and run
`bun test/fixtures.ts`.

## Release

No release process exists yet. The first Rust release needs binary builds and an
install path. Until then, 0.3.1 stays the published version, on npm as
`agses-cli`.

Write release notes for people who use `agses`, from the changes since the last
release. Open with one sentence on what the release brings. Then list changes
under `## Breaking changes`, `## Features` and `## Fixes`, leaving out empty
sections, and end with `## Install`. Follow an earlier release, such as
`gh release view v0.3.0`.
