# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

chronocopy is a Rust CLI for macOS that backs up chosen folders to a NAS share with dated snapshots and restores
any file as it was.

There is no separate spec: the code and its tests are the truth. [README.md](README.md) describes the
behaviour for users, and the generated [llms-full.txt](llms-full.txt) is the full reference.

## Commands

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
UPDATE_DOCS=1 cargo test --test docs   # rewrite llms*.txt and docs/{commands,config,json}.md

cargo test --test e2e a_large_files_copy             # one integration test, by part of its name
cargo test --lib domain::plan                        # unit tests of one module
cargo run -- --config target/dev/config.toml backup  # after scripts/dev-sandbox.sh
```

If `cargo` is not found, rustup from Homebrew lives in `/opt/homebrew/opt/rustup/bin`.

| Script | Does |
| --- | --- |
| `scripts/dev-sandbox.sh` | Makes a toy config under `target/dev/`; `bacon dev` uses it |
| `scripts/try.sh` | Runs chronocopy with the personal `config.local.toml`, which is never committed |
| `scripts/build-release.sh` | Builds and signs the Apple Silicon binary, also used by the release |
| `scripts/release-notes.sh <version>` | Prints that version's changelog section |
| `scripts/brew-formula.sh <version> <sha256>` | Prints the Homebrew formula; the release writes it into `chronocopy/homebrew-tap` |
| `scripts/smb-test.sh` | Runs the real Samba tests (`tests/smb/`) in Docker |
| `node scripts/make-demos.mjs` | Rewrites the README's demos; run it when a report's format changes |

Never run `scripts/try.sh` without a command to test a change: it works on the user's real folders.
Use `CONFIG=<file>` to point it at scratch folders.

## Tests

The files in `tests/` mostly run the built binary, with a plain folder as the NAS, through
`tests/support` (`Env`; `at` and `back_up_at` for chosen dates). Each file's first line says what it
covers. `tests/smb/` needs Docker and is ignored by `cargo test`.

- Pull request CI runs on Linux. macOS-only code and tests are first checked by the release workflow,
  after the merge, so run clippy and the tests on a Mac.
- An agent's shell may allow far more open files than a macOS terminal (256). Code that holds a handle
  per file can pass here and fail for the user: check with `ulimit -n 256`.

## Layers

Dependencies only point downwards.

| Folder | Holds | Rule |
| --- | --- | --- |
| `src/cli/` | `clap` arguments, text and JSON output, prompts, the `ui` window (`tui/`) | The only code that prints, prompts or draws |
| `src/commands/` | One module per command | Only orchestrates; returns a serializable report |
| `src/infra/` | Config, repository, locks, scanning, file primitives (`files.rs`), `sys/` system calls | `infra/repo/` alone builds, writes and deletes NAS paths |
| `src/domain/` | Types, patterns, diff plan, retention, references, dates | Pure: no file system, clock or terminal |

A command returns a report with a `SCHEMA` (`commands/mod.rs`), which `cli/render.rs` prints. List it in
`documents()` in `cli/docs.rs`, or the generated docs leave it out.

## Repository on the NAS

- `objects/` is content-addressed, shared by all hosts and snapshots, and keeps history.
- `current/<host>/<source>/<path>` holds large files: one copy, no history, described by the newest
  manifest that names it.
- `snapshots/<host>/` is the truth. `inventory/<host>` copies the newest snapshot and may be behind.
- `domain::manifest::FORMAT` is the repository format. Raising it locks out every earlier repository, so
  it is a breaking, major release.

## Code rules

- One implementation per concept: `domain::plan` is the only diff engine, `domain::pattern` the only
  matcher, `domain::refs` the only answer to "is this stored file still needed".
- Make mistakes unrepresentable: validated newtypes and enums, not strings and booleans.
- Mounts, locks and temporary files clean up through `Drop`.
- Long commands report `commands::progress` events; only `cli/` draws them.
- No `unwrap` / `expect` outside tests. `unsafe` only in `src/infra/sys/`.
- No trait, generic or layer without a second real use. "Now" is a parameter, not a clock trait.
- Compact, idiomatic Rust; comments only where the reason is not obvious.

## Safety rules no change may break

- Nothing is deleted from the NAS except by `cleanup`, `compress` and `purge`, and none of them deletes
  anything if a manifest is unreadable. `backup --maintain`, which only runs `compress` and `cleanup`, is
  the person's `--yes` for them, given at `schedule install --maintain`.
- `restore` writes only under `--to`, never into a source folder, and never follows a symlink there.
- A failed or interrupted backup writes no snapshot.
- A missing or unreadable source never looks like a deletion.
- The SMB password is never printed, logged or put in a command line.
- Everything on the NAS is written to `tmp/` and renamed into place. A backup stores the files first,
  then the manifest, then the inventory.
- Manifests come from a share that others write to: paths in them are not trusted.
- Without a terminal nothing prompts, and `cleanup`, `compress` and `purge` then need `--yes`.

Scripts depend on the output: JSON fields are only added within a schema version, and exit codes are
never renumbered or reused.

## Changelog and versions

Every change a user can see gets a line in [CHANGELOG.md](CHANGELOG.md) under `Unreleased`.
`version` in `Cargo.toml` is the only version number. Raising it on `main` publishes a release, so
change it only when asked to. A release needs the new number in `Cargo.toml` and `Cargo.lock` and a
dated `## [x.y.z]` heading in the changelog.
