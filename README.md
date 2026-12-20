<h1 align="center">
  <img src="assets/chronocopy-lockup-tile.svg" alt="chronocopy" width="398">
</h1>

chronocopy backs up folders from your Mac to a share on your NAS, and brings back any file as it was
on an earlier day.

- **Only differences are copied.** Unchanged files cost nothing, and identical files are stored once.
- **Every version is kept**, until you decide how long is long enough.
- **Restore by date or by version**, also files you have deleted.

The files on the NAS stay plain files: no encryption, no private format for their content.

> **Early release (0.0.x).** Keep another copy of anything you cannot lose. Connecting to an SMB share
> has not been tried against a real NAS yet.

- [Install](#install)
- [Set up](#set-up)
- [Every day](#every-day)
- [Get files back](#get-files-back)
- [Free space](#free-space)
- [Connecting to the NAS](#connecting-to-the-nas)
- [What is and is not backed up](#what-is-and-is-not-backed-up)
- [Scripts and AI agents](#scripts-and-ai-agents)
- [When something goes wrong](#when-something-goes-wrong)

## Install

chronocopy runs on macOS 11 or newer, on Apple Silicon and Intel.

**From a release:** download `chronocopy-<version>-macos-universal.tar.gz`
and its `.sha256` file from [Releases](https://github.com/chronocopy/app/releases), then:

```bash
shasum -a 256 -c chronocopy-*.tar.gz.sha256
tar -xzf chronocopy-*.tar.gz chronocopy
xattr -d com.apple.quarantine chronocopy
sudo mv chronocopy /usr/local/bin/
```

The `xattr` step is needed once, because the program is not yet notarized by Apple.

**From the source code**, with [Rust](https://rustup.rs) installed:

```bash
cargo install --locked --path .
```

`chronocopy --version` shows which version you have.

## Set up

### 1. Write the config file

```bash
chronocopy config init
```

writes a starter file to `~/.config/chronocopy/config.toml`, with this Mac's name as `host`. It never
overwrites a file. Every setting is explained in [docs/config.md](docs/config.md).

Open the file and set where the backup goes and which folders to back up, for example:

```toml
repo = "/Volumes/backup/chronocopy"   # or use [smb], see below
host = "my-mac"

exclude = ["**/.DS_Store", "**/.Trash/**"]

[[source]]
name = "dev"
path = "~/Development"
exclude = ["node_modules", "target", ".venv"]

[[source]]
name = "docs"
path = "~/Documents"

[retention]
keep_days = 90
```

- **`repo`** is where the backup lives. Its parent folder must already exist.
- **`host`** is the name of this Mac in the backup. Set it: the name macOS reports can change with
  the network, and a new name starts a new history.
- **`[[source]]`** is one folder to back up. `name` must be unique.

Patterns work like in `.gitignore`: `node_modules` matches at any depth, `/build` only at the top of
the source, `*` does not cross `/`. An exclude always wins over an include.

### 2. Check it

```bash
chronocopy config check
```

### 3. Create the repository

```bash
chronocopy init
```

## Every day

```bash
chronocopy diff
```

shows what would be copied and how many bytes. Nothing changes.

```bash
chronocopy backup
```

copies new and changed files and writes a **snapshot**: the list of everything as it is now. If nothing
changed, no snapshot is written. Ctrl-C stops after the current file and writes no snapshot; a second
Ctrl-C quits at once.

To watch a long run, add `--progress`. It also works on `restore` and `check`:

```bash
chronocopy backup --progress
```

```text
[  3%]    1.2 MB  docs/photos/IMG_0412.jpg
[  4%]    310 KB  docs/notes.md  (already stored)
 37%  214/1,032 files  380.0 MB/1.0 GB  62.0 MB/s  docs/raw.dng  copying 45%
```

Each finished file gets a line with the total percentage. The last line redraws with the current file.
Progress goes to stderr, so the report and `--json` are unchanged.

```bash
chronocopy status
```

compares the size of your folders with what is on the NAS.

## Get files back

`restore` always writes into the folder you name with `--to`, as `<folder>/<source>/<path>`. It never
writes over your originals, and it skips files that already exist there unless you add `--overwrite`.

Files are chosen with `<source>/<pattern>`. A folder means everything in it. No pattern means
everything. Put patterns in quotes.

| You want | Command |
| --- | --- |
| See the snapshots | `chronocopy list` |
| See the files on a day | `chronocopy ls --date 2026-12-01` |
| See when a file changed | `chronocopy versions 'docs/budget.xlsx'` |
| A folder as it was on a day | `chronocopy restore --date 2026-12-01 --to ~/Restore 'docs/reports'` |
| All PDFs, newest backup | `chronocopy restore --date latest --to ~/Restore 'docs/**/*.pdf'` |
| The version before the newest | `chronocopy restore --version '~1' --to ~/Restore 'docs/budget.xlsx'` |
| See deleted files | `chronocopy ls --deleted` |
| Get deleted files back | `chronocopy restore --deleted --to ~/Restore 'docs/old'` |
| Everything | `chronocopy restore --date latest --to ~/Restore` |

Add `--dry-run` to see the list and the total size first.

A **date** can be `2026-12-20` (the last backup of that day), `2026-12-20T15:05`, a snapshot id from
`list`, `latest`, or `~1` (one snapshot before the newest).

### Large files

Files over 100 MB keep **one current copy and no history**, so they do not fill the NAS. Restoring an
old date gives you the newest copy of such a file, and the output says so. You can change the limit,
also per file type:

```toml
[large_files]
default_limit = "500MB"
[large_files.by_extension]
mov = "50MB"
dmg = "0"    # never keep history
```

## Free space

A deleted file is never removed from the NAS by `backup`. Only these two commands delete anything.

**`cleanup`** removes history older than the retention period:

```bash
chronocopy cleanup --dry-run
chronocopy cleanup
```

`--keep-days 60` overrides `retention.keep_days`. Every date within the period stays restorable, and
the newest snapshot is never removed. A deleted file is kept for the period, counted from the backup
that noticed the deletion.

**`purge`** removes chosen files from all history of this Mac, right away:

```bash
chronocopy purge 'dev/**/*.log' --dry-run
chronocopy purge 'dev/**/*.log'
```

It shows the list and asks you to type `purge`. If the files are still in your folders, exclude them
in the config too, or the next backup copies them again.

## Connecting to the NAS

You can mount the share yourself and set `repo`. Or let chronocopy connect for each command and
disconnect afterwards. Then remove `repo` and add:

```toml
[smb]
host = "nas.local"
share = "backup"
user = "me"
password = "your-password"
path = "chronocopy"   # folder inside the share
```

The password is stored as plain text, so protect the file:

```bash
chmod 600 ~/.config/chronocopy/config.toml
```

Then try the connection:

```bash
chronocopy config check --connect
```

Before the first `init` this reports that there is no repository yet, which already proves that the
connection works.

The share is mounted below `~/.chronocopy/mnt`, so it does not show up in Finder. If it is already
mounted, chronocopy uses that mount and leaves it mounted. `--no-mount` requires an existing mount.

Several Macs can share one repository, each with its own `host`.

## What is and is not backed up

Backed up: the content, name, modification time and permissions of regular files, so scripts stay executable.

**Not** backed up:

- File owner and group, the setuid, setgid and sticky bits, and the permissions of folders.
- macOS extras: extended attributes, Finder tags, ACLs, resource forks.
- Symbolic links, and empty folders.
- Files whose names are not valid UTF-8 (you get a warning).

A source folder that is missing, unreadable or suddenly empty is **skipped with a warning**, and its
last backup is kept. It is never treated as "everything was deleted".

A file counts as unchanged when its size and modification time are unchanged. `backup --rehash` reads
every file instead. `chronocopy check` reads the files on the NAS and reports damage;
`check --quick` only checks that they exist with the right size.

## Scripts and AI agents

Add `--json` for one machine-readable document; see [docs/json.md](docs/json.md). Without a terminal,
chronocopy never asks anything: `cleanup` and `purge` then need `--yes`.

| Exit code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Error, nothing changed |
| 2 | Finished with warnings |
| 3 | `check` found missing or damaged data |
| 4 | A confirmation was needed but not given |

`chronocopy llm-guide` prints the complete reference for an AI agent. The same text is in
[llms-full.txt](llms-full.txt), with a short index in [llms.txt](llms.txt).

## When something goes wrong

| Message | What to do |
| --- | --- |
| `no repository at …` | The share is not mounted, or you have not run `chronocopy init`. |
| `share smb://… not reachable` | Check that the NAS is on, and the `[smb]` values. |
| `the repository is locked by …` | Another run is working. If it crashed, add `--break-lock`. |
| `others can read the password` | `chmod 600` the config file. |
| `… is newer than the last snapshot` | A backup was interrupted. Run `chronocopy backup` again. |
| `source … skipped` | The folder is missing or unreadable. Terminal may need access to it under System Settings → Privacy & Security. |
| `DAMAGED` or `MISSING` from `check` | Those stored files are bad. `backup` does not repair them by itself: delete the damaged file on the NAS, then run `chronocopy backup --rehash`. |

`chronocopy help <command>` explains every option. All commands: [docs/commands.md](docs/commands.md).

## Developing

See [DEVELOPMENT.md](DEVELOPMENT.md). MIT licence.
