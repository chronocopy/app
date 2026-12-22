# chronocopy

A Rust CLI for macOS that backs up chosen folders to a NAS share with dated snapshots and restores
any file as it was. The build brief is [docs/spec.md](docs/spec.md).

**Spec first:** where code and spec disagree, change the spec first, then the code.

## Commands

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
UPDATE_DOCS=1 cargo test --test docs   # rewrite llms*.txt and docs/{commands,config,json}.md
```

If `cargo` is not found, rustup from Homebrew lives in `/opt/homebrew/opt/rustup/bin`.

| Script | Does |
| --- | --- |
| `scripts/dev-sandbox.sh` | Makes a toy config under `target/dev/`; `bacon dev` uses it |
| `scripts/try.sh` | Runs chronocopy with the personal `config.local.toml`, which is never committed |
| `scripts/build-universal.sh` | Builds the Apple Silicon and Intel binary, also used by the release |
| `scripts/release-notes.sh <version>` | Prints that version's changelog section |

Never run `scripts/try.sh` without a command to test a change: it works on the user's real folders.
Use `CONFIG=<file>` to point it at scratch folders.

## Layers

Dependencies only point downwards.

| Folder | Holds | Rule |
| --- | --- | --- |
| `src/cli/` | `clap` arguments, text and JSON output, prompts, the `ui` window (`tui/`) | The only code that prints, prompts or draws |
| `src/commands/` | One module per command | Only orchestrates; returns a serializable report |
| `src/infra/` | Config, repository, locks, scanning, file primitives (`files.rs`), `sys/` system calls | `infra/repo/` alone builds, writes and deletes NAS paths |
| `src/domain/` | Types, patterns, diff plan, retention, references, dates | Pure: no file system, clock or terminal |

## Code rules

- One implementation per concept: `domain::plan` is the only diff engine, `domain::pattern` the only
  matcher, `domain::refs` the only answer to "is this stored file still needed".
- Make mistakes unrepresentable: validated newtypes and enums, not strings and booleans.
- Mounts, locks and temporary files clean up through `Drop`.
- Long commands report `commands::progress` events; only `cli/progress.rs` draws them.
- No `unwrap` / `expect` outside tests. `unsafe` only in `src/infra/sys/`.
- No trait, generic or layer without a second real use. "Now" is a parameter, not a clock trait.
- Compact, idiomatic Rust; comments only where the reason is not obvious.

## Safety rules no change may break

- Nothing is deleted from the NAS except by `cleanup` and `purge`, and neither deletes anything if a
  manifest is unreadable.
- `restore` writes only under `--to`, never into a source folder, and never follows a symlink there.
- A failed or interrupted backup writes no snapshot.
- A missing or unreadable source never looks like a deletion.
- The SMB password is never printed, logged or put in a command line.

## Changelog and versions

Every change a user can see gets a line in [CHANGELOG.md](CHANGELOG.md) under `Unreleased`.
`version` in `Cargo.toml` is the only version number. Raising it on `main` publishes a release, so
change it only when asked to. A release needs the new number in `Cargo.toml` and `Cargo.lock` and a
dated `## [x.y.z]` heading in the changelog.
