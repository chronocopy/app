# How to work on chronocopy

This guide walks you through setting up your machine, trying out changes safely and publishing a new
version. It is written so that you can follow it even if you have never worked on a Rust project
before.

## What are we building?

You can think of chronocopy as a copy machine that has a memory. It copies your folders to another box,
which is your NAS, and when you run it again the next day it copies only the things that are new. It
also remembers how everything looked on earlier days, so that you can ask for any of it back.

## The tools

| Tool | What it does for you |
| --- | --- |
| **Terminal** | This is the window where you type the things that you want your computer to do. |
| **Rust** | This is the programming language that chronocopy is written in. |
| **cargo** | This is the companion tool of Rust, which builds, tests and runs the program for you. |
| **Git** | This keeps a diary of every change that is made to the code. |

## Get ready

You only have to go through these steps once, when you set up your machine for the first time.

**1.** Open the Terminal application.

**2.** Install the tools. This needs [Homebrew](https://brew.sh), so install that first if you do not
have it yet.

```bash
brew install rustup
```

**3.** Tell your Terminal where it can find the newly installed tools, and then close the window and
open a new one so that the change takes effect.

```bash
echo 'export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"' >> ~/.zshrc
```

**4.** Download the newest stable version of Rust.

```bash
rustup default stable
```

**5.** Finally, go into the folder that contains the code, because all the commands in the rest of this
guide are meant to be typed there.

## The three commands you will use all the time

When you want to **build** the project, which means turning the code into a program that your computer
can run, type:

```bash
cargo build
```

When you want to **run** it, type the command below. Everything that comes after the `--` is handed over
to chronocopy itself, so you can put any of its options there.

```bash
cargo run -- --help
```

When you want to **test** it and let the computer check that you have not broken anything, type:

```bash
cargo test
```

A green `ok` in the output means that all is well. A red `FAILED` means that something is broken, and in
that case you should read the lines just above it, because they explain what the test expected to happen
and what happened instead.

## Play safely

You should never try out new code on your real backup. Be especially careful with the `--config` option,
because if you leave it out, chronocopy will happily use your real configuration.

The easiest way to experiment is to create a toy world. The script below sets one up in the `target/dev/`
folder, with a pretend folder to back up, a pretend NAS and a config file that connects the two.

```bash
scripts/dev-sandbox.sh
```

After that, you can back up the toy folder as often as you like:

```bash
cargo run -- --config target/dev/config.toml backup
```

Try changing something in `target/dev/docs/` and backing up again to see what happens. Whenever you want
to start over from a clean state, just delete the whole `target/dev/` folder.

If you would like to try your changes with your own folders, you can create a private config file
instead. Git is set up to ignore this file, so it stays on your Mac and is never committed.

```bash
cargo run -- --config config.local.toml config init
```

Open the new file, set `repo` to the place where the copy should go and list your folders in the
`[[source]]` sections. Then you can take the guided tour, which asks for your permission before it
copies anything.

```bash
scripts/try.sh
```

The script also accepts any chronocopy command, so you can run something like
`scripts/try.sh backup` through it.

## Dev mode, where everything runs again by itself

If you have used `npm run dev` before, this will feel familiar: you save a file and the computer takes
care of the rest. The tool that does this for us is called **bacon**, and you only need to install it
once.

```bash
brew install bacon
```

To start it, run:

```bash
bacon dev
```

From now on, every time you save the code, bacon builds it again and shows you what a backup of the toy
folder would copy. When you have had enough, press `q` to stop it. There are a few other modes that you
might find useful as well:

| What you type | What happens every time you save |
| --- | --- |
| `bacon dev` | The program is built and then `diff` is run on the toy world. |
| `bacon` | The code is only checked to see that it makes sense, which is the fastest option. |
| `bacon test` | All the tests are run. |
| `bacon clippy` | Clippy, the rather picky code reviewer of Rust, looks over your work. |

## Make a program that you can copy

If you simply want to have the `chronocopy` command available on your own Mac, install it like this:

```bash
cargo install --locked --path .
```

If you need a program to copy to another Apple Silicon Mac, use the script below. It builds and signs
the same program as a release does, at `target/aarch64-apple-darwin/release/chronocopy`.

```bash
scripts/build-release.sh
```

You can copy that file to the other Mac. If it arrives there through a web browser or AirDrop, macOS
will not trust it at first, so run the following command once in the folder where you put the file:

```bash
xattr -d com.apple.quarantine chronocopy
```

## Where does the code live?

It helps to picture the code as four boxes stacked on top of each other, with one important rule: a box
is only allowed to ask the boxes below it for help, never the ones above.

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

All four of these folders are found inside `src/`. When you are looking for the right place to make a
change, this table should point you in the right direction:

| If you want to change... | then you should open... |
| --- | --- |
| Some wording that the program prints | `src/cli/render.rs` |
| What the `chronocopy ui` window shows and which keys it takes | `src/cli/tui/` |
| The animated terminal demos in the README | `scripts/make-demos.mjs`, then run `node scripts/make-demos.mjs` |
| An option that can be typed on the command line | `src/cli/args.rs` |
| The way the progress lines look | `src/cli/progress.rs` |
| What one particular command does | `src/commands/<name>.rs` |
| What counts as new, changed or deleted | `src/domain/plan.rs` |
| How patterns such as `*.log` are matched | `src/domain/pattern.rs` |
| How long the history is kept | `src/domain/retention.rs` |
| How data is written to or read from the NAS | `src/infra/repo/` |
| How the config file is handled | `src/infra/config.rs` |
| How the connection to the NAS is made | `src/infra/mount.rs` |

## How to add a new command

Let us say that you want to add a `chronocopy hello` command. These are the steps that you would follow.

1. First, describe how the command is typed by adding `Hello` to `Command` in `src/cli/args.rs`. The
   `///` comment that you write above it becomes the help text that users will see.
2. Next, create `src/commands/hello.rs`, which does the actual work and returns a report, meaning a
   small structure that holds the answer. Remember to list the new module in `src/commands/mod.rs`.
3. Then teach `src/cli/render.rs` how that report should look when it is printed as text.
4. Connect the pieces together by handling `Command::Hello` in `src/cli/mod.rs`.
5. So that the generated manuals know about it too, add your report to `documents()` in
   `src/cli/docs.rs`.
6. Write a test for the new command in `tests/e2e.rs`.
7. Last of all, let people know about it by adding a line to `CHANGELOG.md` under `Unreleased`.

## Before you say that you are done

There are four things to run, one after the other, before you consider a change to be finished.

**1.** Let the formatter tidy up your code.

```bash
cargo fmt
```

**2.** Ask Clippy whether it has any complaints. The goal is to have none at all.

```bash
cargo clippy --all-targets -- -D warnings
```

**3.** If you have changed a command or an option, regenerate the manuals. You do not need to edit them
by hand, because the computer writes them for you.

```bash
UPDATE_DOCS=1 cargo test --test docs
```

**4.** Run all the tests.

```bash
cargo test
```

## When something turns red

| What you see | What it means | What you should do |
| --- | --- | --- |
| `command not found: cargo` | Your Terminal does not know where to find cargo. | Repeat step 3 of the "Get ready" section and then open a new window. |
| `error[E...]` | Rust cannot make sense of some part of the code. | Read only the first error, fix it and build again. |
| `... is out of date` | The manuals no longer match the program. | Run the `UPDATE_DOCS=1` command shown above. |
| `CHANGELOG.md lacks ...` | The version number was raised, but no notes were written for it. | Add the missing section to `CHANGELOG.md`. |
| `panicked at tests/...` | One of the tests has found a bug. | Compare what the test expected with what it actually received. |

## Testing against a real SMB server

The normal tests use a folder as the pretend NAS. The tests in `tests/smb/` use a real Samba server in a
Docker container instead, and break it on purpose: they pull the plug in the middle of a backup, fill the
share and press Ctrl-C. The `smb` job in `.github/workflows/ci.yml` runs them on every pull request,
once a week and whenever you start it by hand. To run them on your Mac, start Docker Desktop and use:

```bash
scripts/smb-test.sh
```

On a Linux machine with Docker, `sudo` without a password and `cifs-utils`, you can run them directly:

```bash
cargo test --test smb -- --ignored --test-threads=1
```

They are skipped by plain `cargo test`. Note that they test the repository on a cifs mount, not the
`[smb]` mount of chronocopy itself, which only works on a Mac.

## Rules that must never be broken

1. Nothing on the NAS may be deleted by anything other than the `cleanup`, `compress` and `purge` commands.
2. The `restore` command must never write over your original files.
3. A backup that stops halfway through must not pretend that it finished successfully.
4. A folder that has disappeared is not the same thing as a folder in which everything was deleted.
5. The password of the NAS must never be printed anywhere.

## How to publish a new version

A version number such as `1.2.3` consists of three parts, which stand for big changes, new features and
small fixes, in that order.

**1.** Open `Cargo.toml` and change the `version` line, for example to `0.0.2`.

**2.** Open `CHANGELOG.md` and add a heading such as `## [0.0.2] - 2027-01-31`, using the date of the
day, right below `## [Unreleased]`. Everything that was listed as unreleased now belongs to the new
version.

**3.** Build the project once, so that `Cargo.lock` picks up the new number.

```bash
cargo build
```

**4.** Run the tests, and then read through the release notes that are going to be published.

```bash
cargo test
```

```bash
scripts/release-notes.sh 0.0.2
```

**5.** Commit your changes on a branch, open a pull request and merge it into `main`.

That is everything you have to do yourself. An automated workflow on GitHub, defined in
`.github/workflows/release.yml`, notices the new version number, runs all the tests, builds the program
for Apple Silicon and publishes it on the Releases page. If the version number has not
changed, nothing gets published.

After publishing, the workflow's `homebrew` job writes the new formula into
[chronocopy/homebrew-tap](https://github.com/chronocopy/homebrew-tap), so that `brew upgrade` finds the
new version. The formula comes from `scripts/brew-formula.sh`, so change it there and not in the tap.
The job can push only with the `TAP_DEPLOY_KEY` secret of this repository, which is the private half of
a deploy key with write access on the tap. If only this job fails, for example because the key is
missing, fix that and press **Re-run failed jobs** on the same run. **Run workflow** does not help here,
because the release already exists.

Should the workflow fail before the release is published, fix whatever caused the problem and merge the
fix. The workflow only starts by itself when `Cargo.toml` changes, so otherwise open the repository on
GitHub, go to **Actions**, choose **Release** and press **Run workflow**. Do the same if it did not
start at all.
