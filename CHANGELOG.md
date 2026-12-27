# Changelog

All notable changes to chronocopy are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [2.0.0] - 2026-12-27

### Breaking change

- **The repository format is now 2. Repositories and snapshots made by earlier versions cannot be opened**,
  and their history cannot be read with this version. Create a new repository in another folder with
  `chronocopy repo init` and back up again. The old one is left as it is. Until the config points at the new
  repository, every backup stops with an error, scheduled ones too. Every Mac that shares a repository needs
  this version.

### Added

- `snapshots`, `ls`, `versions`, `changes` and `restore` take `--host <NAME>` to read what another Mac backed
  up, without editing `host` in the config.
- `repo hosts` lists the hosts that have backups in the repository.
- Extended attributes, such as Finder tags, comments, custom icons and resource forks, are backed up and
  restored, for files and folders. A change of them alone is recorded without copying the file again
  (`attributes_changed` in `--json`).
- Symbolic links are backed up and restored as links, and are never followed (`link_target` in `--json`).
- Empty folders are backed up and restored (`folders` in the `--json` of `restore`).
- `check --repair` copies missing and damaged stored files to the NAS again from the files on this Mac that
  still have the same content, and reports them as repaired (`repaired` in `--json`). Nothing is deleted, so
  a damaged file no longer has to be removed by hand before `backup --rehash`.

### Changed

- `restore --date` and `restore --deleted` of a large file read snapshots from the newest back, only as far as
  they need to, instead of all of them. A damaged older snapshot that they do not need no longer stops them.
- `backup` reads and writes less on the NAS: the inventory is read once when nothing has changed, and a new
  snapshot is compressed once for the two files it is written to.

## [1.3.1] - 2026-12-25

### Added

- `ls`, `versions`, `changes`, `restore` and `purge` also take real paths, such as `~/.zshrc`, for files
  inside a source.
- `ls --level N` adds up the files by folder instead of listing them, also with `--deleted`.
- `llm-guide --json-formats` prints the formats of the `--json` documents.

### Changed

- `status`, `schedule status` and `schedule install` have single spaces where the scheduler and NAS lines and
  "Run it now:" had double ones.
- `llm-guide` leaves those formats out, which makes it less than half as long, and puts the recipes first.
- Commands that need every snapshot, such as `snapshots`, `versions`, `status` and `ui`, read `jobs` of
  them at once, so they wait less for the NAS. `check` still reads one at a time.
- A pattern that matches no file is reported as a warning, also when other patterns match, so the command
  exits with 2.
- The help of `restore` says how to choose the state, with examples.

### Fixed

- Accented names now match however they are spelled in Unicode, in patterns, in `include`, `exclude` and
  `gitignore_keep`, and in `.gitignore` files. An `exclude` with an accented name could fail to leave its
  folder out. Such a folder now counts as no longer backed up from the next backup on.

## [1.3.0] - 2026-12-25

### Changed

- `cleanup`, `compress` and `purge` delete `jobs` files at once and ask the NAS less about folders.
  `compress` with no snapshot to remove no longer reads any snapshot, so it finishes much sooner and
  does not report a damaged one.
- `cleanup` and `purge` look only at the files that the history they remove named instead of listing the
  whole NAS, so they finish much sooner. Files left by interrupted runs are removed by the new
  `cleanup --sweep`, which lists everything as before. A scheduled `--maintain` run does not sweep.

## [1.2.0] - 2026-12-24

### Added

- `chronocopy changes` lists what was added, changed, deleted or no longer backed up between two
  snapshots. By default it shows what the last backup did; `--from` and `--to` pick other snapshots, and
  patterns and `--exclude` narrow the list.

## [1.1.0] - 2026-12-24

### Added

- `chronocopy repo speedtest` measures how fast the NAS takes and gives back one large file and 1,000
  small ones, and shows the two separately. `--size` sets the size of the large file, 100 MB if not given,
  and `--count` the number of rounds, 2 if not given.
- Tab completion for commands and flags in zsh, bash and fish. Homebrew sets it up with the program;
  otherwise `chronocopy completions <shell>` prints the script.

## [1.0.0] - 2026-12-22

### Added

- chronocopy can be installed with Homebrew: `brew install chronocopy/tap/chronocopy`. Every release
  updates it, so `brew upgrade` gets the new version.

## [0.0.12] - 2026-12-22

### Added

- `chronocopy schedule install --maintain` makes the scheduled runs also run `compress` once a day and
  `cleanup` once a week, after the backup, from 09:00 on or from the hour you give, as in `--maintain 13`.
  They delete from the NAS without asking, so it is off unless you ask for it, and a run never breaks a
  lock. `schedule status`, `status` and `ui` show whether it is on and from which hour; `--json` has it as
  `maintain_hour`.

### Changed

- `chronocopy schedule log` and the Log view of `ui` put an empty line between runs.

## [0.0.11] - 2026-12-22

### Added

- `chronocopy compress` reduces each older day to its last snapshot, so that hourly detail is kept for
  recent days only. `--after-days N` or `retention.compress_after_days` says how many days before today
  stay whole, and `--dry-run` lists the files that would lose a version.

### Fixed

- `chronocopy schedule status`, `status` and the Log view of `ui` warn when the program was replaced after
  the schedule was installed, because macOS may then stop the next run. Run `schedule install` again.

### Changed

- The Browse view of `chronocopy ui` is a two by two grid. The bottom left shows how many files the chosen
  snapshot has, their size and how much of it is new, and the file versions moved to the bottom right, as
  wide as the file list.

## [0.0.10] - 2026-12-22

### Added

- `chronocopy ui` opens a full-screen terminal window: browse the snapshots, their folders and each
  file's versions, restore from there, see the status, run `diff`, `backup` and `check`, and read the log
  of the scheduled runs. It stays connected to the NAS until you quit. `cleanup` and `purge` are not in it.

### Changed

- The short form of `--version` is now `-v`. `-V` no longer works.

### Removed

- Ready-made releases for Intel Macs. The download is now `chronocopy-<version>-macos-arm64.tar.gz`, for
  Apple Silicon only, and about half as large. On an Intel Mac, build from the source code.

### Fixed

- `chronocopy --help` says what the program does again, above the list of commands.

## [0.0.9] - 2026-12-22

### Added

- `config evaluate --level N` shows folders, `N` deep, with their file counts and sizes instead of every
  file; `--level 0` shows only the totals. Without `--level` the list is as before.

### Changed

- `llm-guide`, `llms-full.txt` and the recipes now also cover the first setup, `config evaluate`, macOS
  permissions for scheduled runs, what is not backed up and what to do about common errors.

## [0.0.8] - 2026-12-21

### Added

- `jobs` in the config file sets how many files `backup` copies at the same time, from 1 to 16.
  `config check` shows it, and the live progress line says how many more files are being copied.

### Changed

- `backup` copies 4 files at once unless `jobs` says otherwise. Set `jobs = 1` for one at a time.

### Fixed

- Scheduled backups installed before 0.0.7 no longer write a line per file to the log:
  `backup --timestamp` shows no progress.

## [0.0.7] - 2026-12-21

### Changed

- `backup`, `restore` and `check` show their progress by default. `--no-progress` turns it off and
  replaces `--progress`; `--json` and `--dry-run` also stay quiet. Scheduled backups pass
  `--no-progress`, so the log does not get a line per file.

### Added

- `folders = [...]` adds plain folders without a `[[source]]` section each. A folder is named after
  its last folder name, in lower case (`~/Pictures` is `pictures`); two folders with the same name are
  an error, and a `[[source]]` with a `name` can be used instead.
- `verbose = true` in `[smb]` prints what the connection does on stderr, with the time of each step:
  connecting, retries, how long connecting took, and the disconnect, or why the share was left mounted.
  Stdout and `--json` are unchanged.

## [0.0.6] - 2026-12-21

### Added

- `snapshots` and `status` take `--max-age`, such as `26h` or `2d`, and exit with the new code 5 when the
  newest snapshot is older than that, or there is none. A backup that finds nothing to change writes no
  snapshot, so choose more than your longest stretch without changes.
- `snapshots` and `status` show how old the newest snapshot is and the dedup ratio: the bytes that all
  snapshots refer to, divided by the bytes stored once. `--json` has them as `freshness` and `dedup`
  (`logical_bytes`, `unique_bytes`, `ratio`), and `snapshots` also gives `stored_bytes`.
- Exit codes are now one table in the code, shown in `llms-full.txt` and covered by a test for each number.
- `config edit` opens the config file in `--editor`, `$VISUAL`, `$EDITOR`, or else nano, mcedit or vi, and
  checks the file when the editor closes. `config reveal` shows it in Finder, and `config path` prints
  where it is. `config init` now points to `config edit`.
- `check` also reads and verifies every snapshot manifest and inventory, in `--quick` and in the full mode,
  and warns when a host's inventory is behind its newest snapshot, which an interrupted backup leaves. The
  report has a new `manifests` count.
- `schedule log` shows the output of scheduled runs, the newest 5 by default (`-n N`, `--all`). `--failed`
  keeps only runs that ended in an error, `--follow` keeps printing new output, and `--json` has the runs.

### Changed

- Durations in the config, such as `connect_timeout`, also take `h` and `d`.
- New snapshots and inventories carry a checksum, so a truncated or damaged one is refused instead of
  half-read. Older ones still load.

### Fixed

- A copy that failed on a full share left its temporary file in `tmp/`: the file was deleted while it
  was still open, which such a share refuses. It is now closed first. `cleanup` still removes any that
  a killed run leaves.
- A backup to a share that ran full, hit its quota or failed while flushing could report success and
  record a truncated file in the snapshot: the flush that reported the error was repeated, and the repeat
  said all was well. The error now stops the run, with no snapshot, as for any other failed write. Found
  by the new tests against a real Samba server.
- Two large files whose names differ only in case (or Unicode form), such as `Report.mov` and `report.mov`,
  no longer overwrite each other's `current/` copy on a share that ignores case, such as Samba's default.
  Only one of them keeps a `current/` copy; the other is stored with history, which cannot collide.
  Copies that were overwritten earlier are reported by `check`, and `backup --rehash` copies them again.
- A backup first confirms that every file it just stored is on the share, and writes no snapshot if one is
  missing, so a rename that the share did not keep can no longer leave a snapshot that names it.
- After a backup was killed, every later backup stopped with "locked" until you ran it with `--break-lock`.
  A lock that a crashed run of this Mac left behind is now replaced, with a warning, by `backup`, `cleanup`
  and `purge`. Locks of other hosts and of running processes are never touched.
- A backup that finds nothing to change now also corrects an inventory that an interrupted run left behind
  the newest snapshot.
- Snapshot and inventory writes sync their folder where the share allows it.

## [0.0.5] - 2026-12-21

### Changed

- `list` is now `snapshots`, and `init` is now `repo init`, so that `list` no longer sits beside `ls` with
  a different meaning. The old names are gone. The `schema` names in `--json` output do not change.
- `ls` and `restore` describe `--date`, `--version` and `--deleted` in the same words, and `--dry-run`,
  `--progress` and `--break-lock` read the same on every command. The `--break-lock` help now points to
  `chronocopy ps`. The minimum Rust version for building is now stated in `Cargo.toml` (1.89).

### Fixed

- `cleanup` and `purge` hold less of the history in memory at once (about a quarter less in a test with
  60 snapshots of 30,000 files), `restore` by date reads only the snapshot it needs unless a large file is
  involved, and `check` no longer builds a list of users for every stored file.

### Security

- File names with control characters, such as escape codes or line breaks, can no longer redraw the
  terminal or forge extra lines in text output, warnings and errors. They show as `?`. `--json` is unchanged.
- The SMB password is held in a type that never prints, also while the config file is being read.

## [0.0.4] - 2026-12-21

### Added

- `config evaluate` lists every file your config selects, with sizes and totals per source, using the
  same scan as `backup` and `diff`. Unlike `diff` it also shows files that have not changed, and it needs
  no connection to the NAS.
- `schedule status` tells you whether the scheduled backup is installed and loaded, and `status` shows
  the same in a `Scheduler` line, so that you can see at a glance that automatic backups are on.
- `schedule install` warns when the program is not signed, because macOS then asks for access to the
  NAS, Documents and Desktop again on every scheduled run, and names the command that fixes it.

### Changed

- The release binary is now signed, so macOS remembers the permissions you give it and the scheduled
  backup stops asking on every run.

## [0.0.3] - 2026-12-20

### Added

- `schedule install` sets up a launchd agent that runs the backup every hour, or every few hours with
  `--every`, and `schedule uninstall` removes it again.
- `backup --timestamp` prints the start time first, which makes log files easier to read.
- `ps` shows the other chronocopy runs on your Mac and who holds a lock on the NAS, so that you can tell
  why the disks are busy.

### Fixed

- A command such as `status` or `list` that you run during a backup no longer unmounts the NAS share under
  it. The share now stays connected until the last run that uses it has finished.

## [0.0.2] - 2026-12-20

### Added

- A source can now obey the `.gitignore` files inside it with `gitignore = true`, so that you no longer
  have to list build output and dependency folders yourself. Files that git does not hold either, such
  as `.env`, can still be backed up by naming them in `gitignore_keep`.

## [0.0.1] - 2026-12-20

This is the first release of chronocopy.

### Added

- You can back up several folders into one repository on a mounted share and choose what goes in with
  include and exclude patterns that work like the ones in `.gitignore`. Only new and changed files are
  copied, and identical content is stored just once.
- File permissions are recorded along with the files and restored with them, and when only the
  permissions of a file have changed, this is recorded without copying the file again.
- Every run that finds changes creates a snapshot. The `list`, `ls` and `versions` commands let you
  browse the history, while `restore` brings files back by date, by version or after they have been
  deleted, always into a folder that you choose.
- The `--progress` option of `backup`, `restore` and `check` shows the total percentage and a line for
  every file, and on a terminal it also shows how far the current file has got.
- The `diff` and `status` commands show what would be copied and how much space the backup is using.
- Large files are kept as a single current copy instead of with their full history.
- The `cleanup` command applies a retention period while keeping every date within it restorable,
  `purge` removes chosen files from all of the history, and `check` verifies the stored data.
- On macOS, chronocopy can connect to an SMB share by itself, without ever putting the password on a
  command line.
- Every command supports `--json` and has documented exit codes, and there are `llm-guide`, `llms.txt`
  and `llms-full.txt` for AI agents.
- The `config init` command writes a starter config file for you to edit, and it never overwrites one
  that already exists.

### Known limitations

- Connecting to an SMB share by itself has not been tried against a real NAS yet, although backing up to
  a folder that is already mounted has been.
- The program is not signed or notarized, which means that macOS needs you to run one `xattr` command
  after you download it with a browser.
- File owner and group, extended attributes, symbolic links and empty folders are not backed up.
