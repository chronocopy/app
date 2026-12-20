# How to work on chronocopy (explained very simply)

## What are we building?

A **copy machine with a memory**. It copies your folders to another box (the NAS). Tomorrow it copies
only what is new. And it remembers how everything looked yesterday, so you can ask for it back.

## The tools

| Tool | What it is, in small words |
| --- | --- |
| **Terminal** | A window where you type what the computer should do. |
| **Rust** | The language the program is written in. |
| **cargo** | Rust's helper. It builds, tests and runs the program. |
| **Git** | A diary of every change to the code. |

## Get ready (only once)

**1.** Open Terminal.

**2.** Install the tools. You need [Homebrew](https://brew.sh) first.

```bash
brew install rustup
```

**3.** Tell Terminal where the tools are. Then close the window and open a new one.

```bash
echo 'export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"' >> ~/.zshrc
```

**4.** Get the newest Rust.

```bash
rustup default stable
```

**5.** Go into the folder with the code. Every command below is typed there.

## The three magic words

**Build it** (turn the code into a program):

```bash
cargo build
```

**Run it** (everything after `--` goes to chronocopy):

```bash
cargo run -- --help
```

**Test it** (let the computer check that nothing broke):

```bash
cargo test
```

Green `ok` is good. Red `FAILED` means something broke. Read the lines above it: they say what was
expected and what really happened.

## Play safely

Never try new code on your real backup. If you leave out `--config`, chronocopy uses your real one!

**1.** Make a toy world. It lives in the folder `target/dev/`: a toy folder to back up, a toy NAS and a
toy config.

```bash
scripts/dev-sandbox.sh
```

**2.** Back up the toy folder.

```bash
cargo run -- --config target/dev/config.toml backup
```

Change anything in `target/dev/docs/` and back up again. To start over, delete `target/dev/`.

**With your own folders.** Make your private config. Git ignores it, so it never leaves your Mac.

```bash
cargo run -- --config config.local.toml config init
```

Open it, and set `repo` (where the copy goes) and the `[[source]]` folders. Then take the guided tour.
It asks before it copies anything.

```bash
scripts/try.sh
```

Any command can follow, for example `scripts/try.sh backup --progress`.

## Dev mode (it runs again by itself)

Like `npm run dev`: you save a file, and the computer does the rest. The helper is called **bacon**.

**1.** Install it (only once).

```bash
brew install bacon
```

**2.** Start it.

```bash
bacon dev
```

Every time you save the code, it builds again and shows what a backup of the toy folder would copy.
Press `q` to stop.

| Type | It does this on every save |
| --- | --- |
| `bacon dev` | Build, then run `diff` on the toy world |
| `bacon` | Only check that the code makes sense (fastest) |
| `bacon test` | Run the tests |
| `bacon clippy` | Run the grumpy checker |

## Make a program you can copy

**For your own Mac.** This puts the `chronocopy` command on it:

```bash
cargo install --locked --path .
```

**For any Mac**, old Intel ones too. The result is one file, `target/universal/chronocopy`:

```bash
scripts/build-universal.sh
```

Copy that file to the other Mac. If it came by web browser or AirDrop, the Mac will not trust it.
Say once, in the folder where the file is:

```bash
xattr -d com.apple.quarantine chronocopy
```

## Where does the code live?

Think of four boxes, stacked. **A box may only ask the boxes below it for help.**

```text
  +-----------------------------------------------+
  |  cli/        talks to you: reads what you     |
  |              type, prints the answer          |
  +-----------------------------------------------+
  |  commands/   one helper per job: backup,      |
  |              restore, cleanup ...             |
  +-----------------------------------------------+
  |  infra/      touches the real world: disks,   |
  |              the network, the config file     |
  +-----------------------------------------------+
  |  domain/     only thinks: the rules.          |
  |              Never touches a file.            |
  +-----------------------------------------------+
```

All of them are inside `src/`.

| I want to change... | Open... |
| --- | --- |
| A word the program prints | `src/cli/render.rs` |
| An option you can type | `src/cli/args.rs` |
| The progress lines | `src/cli/progress.rs` |
| What one command does | `src/commands/<name>.rs` |
| What counts as new, changed or deleted | `src/domain/plan.rs` |
| How patterns like `*.log` work | `src/domain/pattern.rs` |
| How long history is kept | `src/domain/retention.rs` |
| Writing to or reading from the NAS | `src/infra/repo/` |
| The config file | `src/infra/config.rs` |
| Connecting to the NAS | `src/infra/mount.rs` |

## How to add a new command

Say you want `chronocopy hello`.

1. **Write what it may be typed like:** add `Hello` to `Command` in `src/cli/args.rs`. The `///` line
   above it becomes its help text.
2. **Do the job:** make `src/commands/hello.rs`. It returns a "report": a little box with the answer.
   Add it to `src/commands/mod.rs`.
3. **Say the answer:** tell `src/cli/render.rs` how the report looks as text.
4. **Connect the wires:** add `Command::Hello` in `src/cli/mod.rs`.
5. **Add it to the manual of the machine:** add the report to `documents()` in `src/cli/docs.rs`.
6. **Test it:** add a test in `tests/e2e.rs`.
7. **Tell people:** add a line to `CHANGELOG.md` under `Unreleased`.

## Before you say "done"

Run these four, one by one.

**1.** Make the code neat.

```bash
cargo fmt
```

**2.** Ask the grumpy checker for complaints. There must be none.

```bash
cargo clippy --all-targets -- -D warnings
```

**3.** If you changed a command or an option, write the manuals again. The computer does it for you.

```bash
UPDATE_DOCS=1 cargo test --test docs
```

**4.** Test everything.

```bash
cargo test
```

## When something is red

| It says... | It means... | Do this |
| --- | --- | --- |
| `command not found: cargo` | Terminal does not know where cargo is. | Do "Get ready" step 3, open a new window. |
| `error[E...]` | The code does not make sense to Rust. | Read the first error only. Fix it. Build again. |
| `... is out of date` | The manuals do not match the program. | Run the `UPDATE_DOCS=1` command above. |
| `CHANGELOG.md lacks ...` | You raised the version but wrote no notes. | Add the section to `CHANGELOG.md`. |
| `panicked at tests/...` | A test found a bug. | Read what it expected, then what it got. |

## Rules that must never break

1. Only `cleanup` and `purge` may delete anything on the NAS.
2. `restore` never writes over your original files.
3. If a backup stops halfway, it must not pretend it finished.
4. A folder that disappeared is not the same as "everything was deleted".
5. The NAS password is never printed.

The design is described in [docs/spec.md](docs/spec.md). If you want the program to behave
differently, **change the spec first**, then the code.

## How to publish a new version

A version number looks like `1.2.3`: big change, new feature, small fix.

**1.** In `Cargo.toml`, change the `version` line, for example to `0.0.2`.

**2.** In `CHANGELOG.md`, add the line `## [0.0.2] - 2027-01-31` (with today's date) right below
`## [Unreleased]`. What was "unreleased" now belongs to the new version.

**3.** Build once, so `Cargo.lock` learns the new number.

```bash
cargo build
```

**4.** Test, and read the notes that will be published.

```bash
cargo test
```

```bash
scripts/release-notes.sh 0.0.2
```

**5.** Commit and push to `main`.

That is all. A robot on GitHub (`.github/workflows/release.yml`) sees the new number, tests
everything, builds one program for both kinds of Mac, and puts it on the Releases page. If the number
did not change, nothing is published.

If the robot fails, fix the cause and push. If nothing started at all, open the repository on GitHub,
then **Actions**, **Release**, **Run workflow**.
