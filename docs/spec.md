# chronocopy: design spec

Spec as of 2026-12-20, amended the same day while planning stage 1. This file is the build brief for implementing chronocopy; where code and spec disagree, update the spec first.

`chronocopy` is a single Rust command-line binary for macOS that backs up several chosen folders to a mounted NAS share, copies only what changed, and can roll any file, folder or whole backup back to a past date.

## Goals and non-goals

Goals:

- Back up **several source folders** (for example `~/Development` and `~/Documents`) into one repository on a mounted SMB or NFS share.
- Include and exclude files with glob patterns, per source and globally.
- Optionally obey the `.gitignore` files inside a source, so a folder of many projects needs no hand-written excludes.
- Show the diff and the **transfer size before copying** (`chronocopy diff`), then copy only new or changed files.
- Keep a **remote inventory** on the NAS, so a run never has to scan the whole NAS.
- Keep **history**: every backup is a snapshot that can be restored by date.
- Skip history for **large files** (default over 100 MB, configurable per file type): they keep a single current copy.
- Ship as one universal macOS binary (Apple Silicon and Intel), open source, built and released by GitHub Actions.

Non-goals for the first version:

- No server component: the NAS is just a folder.
- No encryption, no compression of file contents: files on the NAS stay plain and readable.
- No macOS metadata (extended attributes, ACLs, Finder tags, resource forks). Unix permission bits are kept for files.
- No block-level or partial-file deltas: a changed file is copied whole.
- No scheduler of its own: `chronocopy schedule install` hands scheduled runs to launchd (see below).

## Architecture and NAS layout

All logic runs in the client. The repository is a plain folder on the mounted share, and several Macs can share one repository, each under its own host name.

```
<repo>/                         e.g. /Volumes/backup/chronocopy
  repo.toml                     format version, created-at
  objects/ab/cd/abcd…ef         one whole file per unique content (BLAKE3 hash)
  current/<host>/<source>/…     large files: one current copy, no history
  snapshots/<host>/2026-12-20T14-30-00Z.json.zst   one manifest per backup run
  inventory/<host>.json.zst     copy of the latest manifest (the remote inventory)
  locks/<host>.lock             one writer per host at a time
  tmp/                          partial writes, renamed into place when complete
```

A backup run works in five steps:

1. Read the remote inventory for this host (one small file).
2. Walk the local source folders, applying include and exclude patterns and, where a source asks for it, `.gitignore` files.
3. Compare each file’s size and modification time with the inventory. Only files that differ are hashed.
4. Copy new content into `objects/` (or `current/` for large files), skipping any object that already exists.
5. Write the new snapshot manifest, then replace the inventory. A run that fails before step 5 leaves no snapshot, so the previous state stays valid.

**Several files at once.** Step 4 stores up to `jobs` files at the same time: a top-level key of the config, from 1 to 16, default 4, with no command-line flag. Anything outside that range is a config error. It applies to `backup` only; `restore` and `check` work on one file at a time. Each file of a copy waits for several answers from the share, so overlapping those waits shortens a run with many small files. The report, the warnings, the manifest and the safety rules are the same as for one at a time, and two files with the same content are still uploaded once, although which of the two is shown as already stored can differ between runs. After an error that ends the run, or a first Ctrl-C, no new file is started, the running ones finish and no snapshot is written. `config check` shows the value.

## Inventory, objects, snapshots and large files

The remote inventory is what makes runs fast: one read gives the full last-known state, so the NAS is never scanned.

**Snapshot manifest.** A zstd-compressed JSON file per run, holding the host, the time, the config sources, and one entry per file:

| Field | Meaning |
| --- | --- |
| `source` | Source name from the config, e.g. `dev` |
| `path` | Path relative to the source root |
| `size` | Bytes |
| `mtime` | Modification time, nanoseconds since epoch |
| `mode` | Unix permission bits (`rwx` for user, group and others); setuid, setgid and sticky are not kept |
| `hash` | BLAKE3 of the content (hex) |
| `store` | `object` (has history) or `current` (large file, latest copy only) |

**Objects.** History files are stored once per unique content at `objects/<2 hex>/<2 hex>/<hash>`, as the plain original bytes. Unchanged files cost nothing in a new snapshot, and the same file in two folders or on two Macs is stored once.

**Large files.** A file whose size is over its limit is copied to `current/<host>/<source>/<path>` and overwritten in place (write to `tmp/`, then rename). Limits come from `[large_files]`: a default (100 MB) and per-extension overrides, where `0` means always current-only. Restoring an old date gives the current copy of such a file, and the restore output says so.

The `object` or `current` class of a file is decided again on every run, so a changed limit also applies to unchanged files. A `current/` copy is replaced before the manifest is written, so an interrupted run can leave a copy newer than the latest snapshot. `check` reports such a copy as a warning, not as damage, and the next backup records it.

**Names that fold together.** A share may treat two names as one: Samba and Windows servers ignore case, and some servers change the Unicode form of a name. Two large files whose names differ only in that way, such as `Report.mov` and `report.mov`, would then share one `current/` file, and the second would overwrite the first. So a file is kept as a `current/` copy only if no other file in the same host and source has a name that folds to the same one, where folding is Unicode NFC and lowercase. Otherwise it is stored as a history file (`object`), whatever its size, because objects are named by content and cannot collide. Which file keeps the `current/` copy is decided in this order, so the answer does not change from run to run:

- a file that already has one, in the last manifest or in a tombstone that is carried forward, keeps it, and so does a tombstone's file;
- of several new files, the first in byte order of the path keeps the `current/` copy and the others become history files.

This is decided again on every run, like the size limit, and nothing is copied for it except what a change of class always copies. It applies on every share, case-sensitive or not, so the result never depends on the server. A repository whose copies already collided is not repaired by itself: `check` reports the overwritten copy as damaged, and `backup --rehash` copies it again, while the other file is stored as a history file from then on. `config evaluate` has no earlier backup to look at and marks large files by size alone.

**Deleted files are kept.** A file deleted locally is never removed from the NAS by `backup`. The new snapshot records a tombstone for it in its `deleted` list (source, path, deleted\_at, and the last version’s hash, size, mtime and store), and every later snapshot carries the tombstone forward; `backup` never expires it. This keeps the last version stored and restorable, small or large, for N days after the deletion, however rarely backups run. Only `cleanup` removes it after that. A large file deleted locally keeps its `current/` copy on the same terms. There is one retention period for everything (not per folder or file type): `cleanup --keep-days N`, or `retention.keep_days` when the flag is left out.

**Removed from the config is not deleted.** When a source is removed from the config, or a new exclude pattern or `.gitignore` line stops matching files that still exist locally, `backup` deletes nothing. New snapshots simply stop including those files, and they are reported as “no longer backed up”, not as deleted (no tombstone). Older snapshots keep them until `cleanup` ages those snapshots out. To drop them from every snapshot right away, use `purge`.

**Missing sources are never “everything deleted”.** If a source root is missing, unmounted or unreadable, or exists but is empty while the inventory has files for it, `backup` and `diff` warn loudly, skip that source and carry its previous entries forward unchanged. The other sources are backed up normally, and the exit code is non-zero so scripts notice. `--strict` turns the warning into an error.

**Trust check.** If a file’s size and mtime match the inventory, it is treated as unchanged. Changed permissions alone are recorded and reported without copying anything. `backup --rehash` hashes everything for a paranoid run, and `check` re-hashes the stored files on the NAS.

## Configuration

One TOML file at `~/.config/chronocopy/config.toml` (override with `--config`). Patterns are gitignore-style globs matched against the path relative to each source; excludes win over includes.

```toml
repo = "/Volumes/backup/chronocopy"
# host = "csaba-mbp"            # defaults to the machine's host name
# jobs = 4                      # files `backup` copies at once, 1 to 16

exclude = ["**/.DS_Store", "**/.Trash/**"]   # applies to every source

folders = ["~/Pictures", "~/Music"]          # plain folders: sources `pictures` and `music`

[[source]]
name = "dev"
path = "~/Development"
exclude = ["**/node_modules/**", "**/target/**", "**/.venv/**"]
gitignore = true                  # optional; also obey the .gitignore files inside
gitignore_keep = [".env*"]        # back these up even when gitignored

[[source]]
name = "docs"
path = "~/Documents"
include = ["**"]                  # optional; default is everything

[large_files]
default_limit = "100MB"
[large_files.by_extension]
mov = "50MB"
dmg = "0"                         # never keep history
iso = "0"

[retention]
keep_days = 90                    # default for `cleanup`; --keep-days overrides it
```

**Plain folders.** `folders` lists folders that need no rules of their own, without a `[[source]]` section each. Such a folder is a source like any other, with only the global `exclude` applied, and its name is the last part of its path in lower case (`~/Pictures` is `pictures`). It can be mixed with `[[source]]` sections; the `folders` come first. If two sources would get the same name, or a path has no usable last part (`/`), the config is rejected and says to use a `[[source]]` with an explicit `name`. Names are never made up or renamed automatically, because a changed name would leave a source's history behind under the old one.

`chronocopy config check` validates the file and prints the resolved sources and patterns.

`chronocopy config evaluate` shows what those rules select on disk right now: every file the next backup would look at, per source, with its size, a mark on large files that keep only a current copy, and totals per source and overall. It runs the same scan as `backup` and `diff` (`infra::scan`, with the same `.gitignore` handling, `gitignore_keep`, include/exclude precedence and avoided repository folder), so the two cannot disagree, and the same warnings apply. With `--level N` it adds the files up by folder, `N` folders deep, instead of listing them: each line is a folder with its file count and size. Every file is counted in exactly one line, so the lines add up to the source total. A folder above level `N` counts only the files directly in it and says so, because its subfolders have lines of their own; the files directly in the source are one such line, printed last. `--level 0` leaves only the totals. In JSON, `folders` holds these lines (`path` is `null` for the source itself) and `files` is empty; without `--level` there is no `folders`. The config file is the only other input; it needs no NAS connection and no earlier backup, and unlike `diff` it also lists files that have not changed. The JSON schema is `chronocopy.config-evaluate/1`.

`chronocopy config init` writes a starter file to the same place: the commented example, built into the binary, with this Mac’s name as `host` and mode `0600`. It never overwrites a file. A command that finds no config says to run it.

`chronocopy config path` prints where the config file is, so a script can use it (`cat "$(chronocopy config path)"`); it works before `config init`. JSON schema `chronocopy.config-path/1`, with `exists`.

`chronocopy config edit` opens the file in an editor and waits for it: `--editor`, else `$VISUAL`, else `$EDITOR`, else the first of `nano`, `mcedit` and `vi` on `PATH`. The editor may have arguments (`code -w`); it is split on spaces and run without a shell, and only the file's path is added, so the SMB password never reaches a command line. A missing file is an error that says to run `config init`; `edit` never creates one. When the editor exits successfully the file is loaded once, and a problem in it (a mistake, or a password that others can read) is a warning with exit code 2. An editor that returns before the file is saved, such as `code` without `-w`, makes that check see the old file. Needs no NAS. JSON schema `chronocopy.config-edit/1`.

`chronocopy config reveal` selects the file in Finder (`open -R`), for those who would rather not use a terminal editor. It reports like `config path`, needs the file to exist, and is macOS only.

**`.gitignore` files.** `gitignore = true` on a source makes it skip what the `.gitignore` files inside it ignore. It is off by default.

- Every `.gitignore` from the source root down is read and applies to its own folder and everything below. A deeper file wins, `!` re-includes, and nothing inside an ignored folder can be re-included, as in git.
- Config `exclude` wins over everything, then `gitignore_keep`, then `.gitignore`. `include` still narrows the result and does not bring back ignored files.
- `gitignore_keep` is for ignored files that git does not hold either, such as `.env`. Its patterns work like `include`. It does not look inside an ignored folder unless it names that folder (`secrets/`). Setting it without `gitignore = true` is a config error.
- Not read: `.gitignore` files above the source root, `.git/info/exclude`, the global git ignore file and the git index. So a force-added (tracked but ignored) file is skipped unless kept.
- A `.gitignore` that cannot be read, or a line in it that is not a valid pattern, gives a warning and ignores nothing, so a mistake backs up more, not less.
- Matching is case-sensitive, like the config patterns. A `.gitignore` that is a symbolic link is not followed, as in git.
- One known difference from git: the `ignore` crate reads `{a,b}` as “a or b”, where git takes the braces literally.

## NAS connection (SMB)

chronocopy connects to the SMB share itself at the start of every command that needs the repository, and disconnects when it is done, also after an error or Ctrl-C. Credentials live in the config file.

```toml
# Instead of `repo = ...`, describe the share; the repository is <mount point>/<path>.
[smb]
host = "nas.local"
share = "backup"
user = "csaba"
password = "plain-text-password"   # file must be chmod 600
path = "chronocopy"                # folder inside the share that holds the repository
# mount_point = "~/.chronocopy/mnt/backup"   # default; private, hidden from Finder
connect_timeout = "30s"
retries = 3
verbose = false                    # true: print connect and disconnect lines on stderr
```

Set either `repo` (a path that is already mounted, chronocopy never mounts or unmounts it) or `[smb]`, not both. `--no-mount` on any command uses an existing mount of the same share instead of connecting.

**How it mounts: the macOS NetFS framework.** chronocopy calls `NetFSMountURLSync` from Rust (FFI through `core-foundation`), passing user and password as function arguments. The options ask for no UI, a soft mount and mounting at exactly the configured mount point.

| Option | Credentials exposed? | Verdict |
| --- | --- | --- |
| NetFS API (`NetFSMountURLSync`) | No: passed in memory, never in a command line or file | **Chosen.** Same mechanism Finder uses; needs a small FFI layer |
| `mount_smbfs //user:pass@host/share` | Yes: the password is in the process arguments, visible to `ps` while it runs | Rejected |
| `mount_smbfs -N` with a password in `~/Library/Preferences/nsmb.conf` | A second plain-text copy of the password on disk | Fallback only if NetFS breaks on a future macOS |

**Rules:**

- **Ownership.** Before mounting, chronocopy lists current mounts (`getfsstat`). If the same `//user@host/share` is already mounted, by Finder or by hand, it uses that mount and never unmounts it. It only unmounts a mount at its own mount point, and only when no other run is using the share (see below).
- **Clean disconnect.** Unmount runs from a guard that fires on success, on error and on Ctrl-C. The first Ctrl-C stops after the files being copied, writes no snapshot, releases the lock and unmounts; a second Ctrl-C exits at once. Unmount uses `unmount(2)` and, if the share is busy, retries for 10 seconds, then reports the mount point instead of forcing it.
- **Concurrent runs.** Runs on one machine share the mount at chronocopy’s own mount point: whichever finishes last unmounts it, whether or not it was the one that mounted it. Each run holds a shared `flock` on `~/.chronocopy/run/<share>.lock` while it is connected, `--no-mount` runs included, and unmounts only after turning it into an exclusive one, which a new run waits for before it looks at the mounts. The kernel drops the lock when a process dies. A `--no-mount` run never unmounts, so if it finishes last the share stays mounted until a later run releases it.
- **Leftover mounts.** If a crash left chronocopy’s own mount point mounted, the next run reuses it and unmounts it at the end, unless another run is still using it.
- **Timeouts and retry.** Connecting gives up after `connect_timeout` and retries `retries` times with growing pauses (2 s, 5 s, 10 s). The soft mount makes file operations fail instead of hanging when the NAS drops off; a failed copy is retried once, then the run stops cleanly without writing a snapshot.
- **Password hygiene.** If the config file holds a password and its permissions are wider than `0600`, every command prints a warning with the `chmod 600` fix. The password is never printed: `config check` shows it as `********`, and errors and logs show `smb://csaba@nas.local/backup`, never the password.
- **Mount point.** Defaults to `~/.chronocopy/mnt/<share>`, created with mode `0700`, so the share does not appear in `/Volumes` or the Finder sidebar while a backup runs.
- **Connection log.** With `verbose = true` in `[smb]`, every command that connects prints one line per step on stderr, each starting with the local time: `smb: connecting to smb://csaba@nas.local/backup`, `smb: attempt 1 failed (<reason>), retrying in 2s`, `smb: connected in 7.1s, attempt 2, at <mount point>` (or `smb: already mounted at <mount point>, using it`), and at the end `smb: disconnecting` and `smb: disconnected in 0.4s`, or `smb: left mounted at <mount point> (<why>)` when another run still uses the share, the mount is not chronocopy's own, or `--no-mount` was given. Stdout is never touched, so `--json` still prints one document, and the lines reach the log of scheduled runs. They never contain the password. A share that fails to unmount is still reported by the usual `warning:` line.
- **Test.** `chronocopy config check --connect` mounts, checks that `repo.toml` is readable and writable, and unmounts.
- **Later: Keychain.** Stage 2 can add `password_source = "keychain"`, reading the password from the macOS Keychain so the config holds no secret. The plain-text `password` stays supported.

## Commands

| Command | What it does |
| --- | --- |
| `chronocopy backup` | Copies new and changed files and writes a snapshot. `--rehash` hashes every file instead of trusting size and mtime |
| `chronocopy diff` | Dry run: added, changed, deleted and no-longer-backed-up files per source, with file counts and bytes to transfer (history vs current-only), plus warnings for missing sources. Same as `backup --dry-run` |
| `chronocopy status [--max-age D]` | Size overview: local size per source next to the size on the NAS, which can be larger, plus the dedup ratio (see below). `--max-age` exits 5 when the newest snapshot is older than `D` |
| `chronocopy check` | Integrity check: re-hashes stored files and reports missing or damaged ones. `--quick` only checks that each file exists with the right size. Both modes also read and checksum-verify every snapshot manifest and inventory, and warn when a host's inventory is behind its newest snapshot (an interrupted backup) |
| `chronocopy cleanup [--keep-days N]` | Deletes snapshots that are no longer needed to restore any date in the last N days, and tombstones of files deleted more than N days ago, then removes stored files that nothing refers to any more. Without `--keep-days` it uses `retention.keep_days`; with neither it refuses to run. `--dry-run` lists what would go and the space freed |
| `chronocopy purge <pattern...>` | Removes matching files from every snapshot and deletes their stored data, e.g. after dropping a source from the config. Always shows the list first and asks for confirmation (see below) |
| `chronocopy snapshots [--max-age D]` | Lists snapshots for this host: id, time, file count, total size, new bytes; then the newest snapshot's age, the bytes stored and the dedup ratio. Reads only manifests, so it is the cheap check for monitoring. `--max-age` exits 5 when the newest snapshot is older than `D` (a duration such as `90m`, `26h` or `2d`) or there is none |
| `chronocopy ls --date <date> [pattern...]` | Lists files as they were at a date, with the same patterns as `restore`. `--deleted` lists kept deleted files instead |
| `chronocopy versions <pattern...>` | Shows when matching files changed: one row per version with snapshot date, change type, size, modification time and content hash (see below) |
| `chronocopy restore (--date <date> \| --version ~N) --to <dir> [pattern...]` | Copies files as they were at a date into a local target folder. The target is required, and original local files are never overwritten. `--deleted` restores the last version of kept deleted files. `--dry-run` lists the files and total size first |
| `chronocopy schedule install [--every N]` | Writes and loads a launchd agent that runs `backup` every N hours (see below). `--dry-run` prints it and changes nothing |
| `chronocopy schedule uninstall` | Unloads and removes that agent; needs no config |
| `chronocopy schedule status` | Shows whether the agent file exists and whether launchd has it loaded; needs no config |
| `chronocopy schedule log [-n N \| --all] [--failed] [--follow]` | Shows the output of scheduled runs, one block per run, newest 5 by default (see below); needs no config |
| `chronocopy ps` | Shows other chronocopy runs: the processes on this Mac and the locks in the repository (see below) |
| `chronocopy repo init` | Creates the repository layout at `repo` and writes `repo.toml` |
| `chronocopy config check` | Validates the config and prints the resolved sources and patterns |
| `chronocopy config evaluate [--level N]` | Lists every file the config selects, with its size, per source: the same scan `backup` and `diff` start from, without the NAS or any comparison. `--level` adds them up by folder instead |
| `chronocopy config init` | Writes a starter config file to edit; never overwrites one |
| `chronocopy config path` | Prints where the config file is |
| `chronocopy config edit [--editor <cmd>]` | Opens the config file in `$VISUAL`, `$EDITOR`, nano or mcedit, then checks it |
| `chronocopy config reveal` | Shows the config file in Finder |
| `chronocopy ui` | A full-screen terminal window to browse snapshots, restore, back up and check (see below); needs a terminal |
| `chronocopy llm-guide` | Prints `llms-full.txt` for the installed version |
| `chronocopy help --all` | Prints the help of every command |

Further flags: `restore --overwrite` replaces files that already exist under `--to`; `--break-lock` clears a stale lock; `--strict` turns a skipped source into an error.

**Scheduling.** `schedule install` writes `~/Library/LaunchAgents/com.chronocopy.backup.plist` and loads it with `launchctl`, one agent per user, so installing again replaces it.

- The agent runs the binary that installed it: `<binary> --config <absolute path> [--no-mount] backup --timestamp --no-progress`, without a shell, so that the log does not get a line per file. The path is not resolved through symlinks.
- The config is validated first. Nothing is mounted, and no password goes into the file.
- `--every N` is in hours and one of 1 (default), 2, 3, 4, 6, 8, 12 or 24, so runs fall at the same times every day. It uses `StartCalendarInterval`, so a run missed during sleep starts on wake.
- Output goes to `~/Library/Logs/chronocopy.log`. `backup --timestamp` prints the local start time first and shows no progress, so that an agent installed before 0.0.7, without `--no-progress`, keeps the log short.
- A share that is not mounted needs no special case: the run fails, logs why and writes no snapshot.
- Installing again or uninstalling stops a run that is in progress, which then writes no snapshot.
- `install` and `uninstall` need macOS; `--dry-run` works anywhere.
- `schedule status` reports two facts: whether the agent file exists (`installed`) and whether launchd has the agent loaded (`loaded`, from `launchctl print`; always `false` off macOS). It changes nothing, needs no config and exits 0 whether or not an agent is there. A file that is not loaded, or a loaded agent whose file is gone, is reported as such with the command that fixes it. `status` shows the same answer in its own output. If `launchctl` cannot be run, `loaded` is `false` and a warning says why; it is never an error.
- `schedule log` shows what the scheduled runs wrote, as runs. It needs no config, NAS or launchd, and only reads.
  - The file is the `StandardOutPath` of the installed agent file, or `~/Library/Logs/chronocopy.log` if there is no agent file or it cannot be read, so the log of an uninstalled agent can still be read. A missing log is not an error: it says that no scheduled run has written one, and exits 0.
  - A run starts at a `--- <local time>` line (what `backup --timestamp` prints) and lasts until the next one. Text before the first such line is a run without a start time. A run is `failed` if one of its lines starts with `error:`, else `warnings` if one starts with `warning:`, else `ok`.
  - It shows the newest 5 runs, oldest first. `-n N` shows the newest N, `--all` every run. `--failed` keeps only failed runs and is applied before `-n`. Output is shown with control characters as `?`.
  - `--follow` shows the runs, then keeps printing what is appended to the log until interrupted. It cannot be combined with `--json`, `--failed` or `--all`.
  - `--json` prints `runs` (`started` with the offset or `null`, `outcome`, `output`), `total_runs` before `--failed` and `-n`, the `log` path read and whether it `exists`.
- **Privacy prompts.** A launchd run is its own “responsible process” for macOS privacy (TCC), so it is asked for the network volume and for each protected folder (Documents, Desktop, …) separately, and a grant is remembered only for a binary with a real code signature. A binary that is unsigned or only linker-signed (what `cargo build` makes) is asked again on every run. The release binary is therefore ad-hoc signed after `lipo` with the fixed identifier `com.chronocopy.cli`, and `schedule install` adds a warning (exit code 2) when the program is unsigned or linker-signed, naming the `codesign --force --sign - --identifier com.chronocopy.cli <program>` fix. A new binary has a new hash and is asked once again, once per area; Full Disk Access for the binary avoids the questions altogether.

**Running runs.** `ps` answers “is something of mine using the NAS right now?”. It takes no lock in the repository and writes and deletes nothing there.

- It lists every other chronocopy process on this machine, whatever command it runs: pid, start time and command line, as `/bin/ps` reports them.
- It lists the locks in the repository: host, `backup` or `maintenance` (`cleanup` and `purge`), pid and start time. A maintenance run is listed once, although it also holds its host lock.
- A lock of this host whose process is not running here is marked `stale`: a crashed run left it, and `--break-lock` clears it.
- `check`, `diff`, `status` and `restore` take no lock, so those of other hosts cannot be seen.
- It makes one connect attempt. An existing mount is used and stays mounted; `ps` unmounts only a share that it had to connect to itself, and only if no other run is using it.
- A missing config or an unreachable NAS does not stop the local list: the locks are reported as not checked, with a warning and exit code 2.

**Progress.** `backup`, `restore` and `check` show progress unless you pass `--no-progress`, and `--json`, `--dry-run` and `backup --timestamp` (a run that is meant for a log file) also turn it off. It writes to stderr: one line per finished file with the total percentage (and whether it was already stored or skipped), and, when stderr is a terminal, a live line below with files, bytes, speed and the current file’s own percentage. While several files are being copied, it shows the one that has been running longest and how many more there are. The percentage goes by bytes, or by files for `check --quick`. Reports on stdout are the same with and without it.

**Terminal window.** `chronocopy ui` is a full-screen front end, in the manner of lazygit, for the everyday commands. It adds no behaviour of its own: every view runs the same command code as the command line, so locks, safety rules and reports are the same. `cleanup` and `purge`, the commands that delete from the NAS, are not in it.

- It connects once and stays connected until it is closed, then disconnects. A scheduled backup can run meanwhile; it leaves the share mounted because it is in use. A failed connection is retried with `R`.
- It has four views, chosen with `1` to `4`.
  - **Browse:** the snapshots, newest first; the folder tree of the chosen one, or with `D` its kept deleted files; and the versions of the chosen file. `r` restores the chosen file, folder, source or version.
  - **Status:** what `status` prints.
  - **Backup:** `d` shows what `diff` prints; `b` asks, then runs `backup` with its progress.
  - **Log & check:** what `schedule status` and `schedule log` print; `c` runs `check --quick` and `C` a full `check`.
- A restore asks for the target folder (absolute or `~/`), with `Tab` to allow overwriting, shows the dry run and asks again. It is `restore --date <snapshot>` for exactly the chosen path, in which `*`, `?` and `[` are ordinary characters.
- One command runs at a time, and browsing what is already loaded goes on meanwhile. `Esc` stops a running command as Ctrl-C would: after the current file, and without a snapshot. `q` asks first while one runs.
- It never clears another run's lock; the message says how to do that on the command line.
- File names are shown with control characters as `?`.
- Without a terminal, or with `--json`, it is a usage error, so scripts and agents are never left waiting.

**Snapshot ids and dates.** Any number of snapshots per day is fine. Each snapshot’s id is its UTC start time to the second, e.g. `2026-12-20T14-30-00Z` (dashes instead of colons, which SMB file names do not allow), so ids are unique, sort by time and need no counter. In the rare case two runs would start in the same second, the second run waits for the next second. `snapshots` shows every snapshot with its local time, and also a short index (`~0` newest, `~1` the one before, and so on).

A `<date>` accepts:

| Form | Picks |
| --- | --- |
| `2026-12-20` | The last snapshot at or before the end of that day, local time |
| `2026-12-20T15:05` or `2026-12-20T15:05:09` | The last snapshot at or before that local time |
| `2026-12-20T14-30-00Z` | Exactly that snapshot id |
| `latest` or `~0` | The newest snapshot |
| `~1`, `~2`, ... | One, two, ... snapshots before the newest |

A time without seconds covers its whole minute, so a time copied from `snapshots` or `versions` finds that snapshot. If no snapshot is old enough, the command stops and names the oldest one.

**Restore filters.** `restore` and `ls` select files with patterns of the form `<source>/<glob>`: the first segment is the source name, the rest is a glob on the path inside it. Several patterns can be given and a file matching any of them is selected; no pattern means everything.

| Pattern | Selects |
| --- | --- |
| `docs/**/*.pdf` | Every PDF in the `docs` source |
| `dev/chronocopy/src` | That folder and everything under it (a plain folder path means the whole subtree) |
| `dev/notes.md` | One file |
| `*/**/*.xlsx` | Every Excel file in all sources |

`--exclude <pattern>` takes the same form, can be repeated, and wins over the selecting patterns, e.g. `--exclude 'dev/**/target/**'`. Quote patterns so the shell does not expand them.

Files land in `<dir>/<source>/<relative path>`, so the layout matches the original and can be copied back by hand. Example: `chronocopy restore --date 2026-12-01 --to ~/Restore 'docs/**/*.pdf'`.

**File versions.** `versions` answers “when did this file change?” by walking this host’s snapshots oldest to newest and printing a row each time a matching file’s hash appears, changes or disappears. It uses the same `<source>/<glob>` patterns, and groups rows by file when a pattern matches several:

```
$ chronocopy versions dev/chronocopy/src/main.rs
dev/chronocopy/src/main.rs
  ver  snapshot            change     size     modified           hash
  ~2   2026-12-01 18:00    added      4.1 KB   2026-12-01 17:52   3f9a1c0e
  ~1   2026-12-05 09:30    modified   5.8 KB   2026-12-05 09:12   b72d44a1
  ~0   2026-12-18 21:00    modified   6.2 KB   2026-12-18 20:47   0c1e9f3b
       2026-12-20 14:30    deleted
```

**Per-file versions (`~N`).** Besides snapshot indexes, `~N` can count a file’s own versions: `chronocopy restore --version ~1 --to ~/Restore dev/chronocopy/src/main.rs` restores the version before the newest one of that file, wherever it falls in the snapshot list.

- `~0` is the newest stored version, `~1` the one before, and so on, matching the `ver` column of `versions`. Only real content changes count (added or modified), not every snapshot.
- A deleted marker is not a version, because it has no content. For a file that is deleted now, `~0` is its last version before the deletion, as long as it is still kept.
- A pattern that matches several files counts per file: each file gets its own `~1`. Files with fewer versions are skipped and listed in a warning.
- Large current-only files have only `~0`; asking for `~1` is an error that says why.
- `--version` and `--date` cannot be combined. `ls --version ~N` shows which version of each file would be picked, as a dry run.

* The snapshot column says when a backup first saw the version; the modified column is the file’s own mtime, usually the closer answer to “when did it change”.
* Snapshots where nothing changed are not shown. `--all` shows every snapshot, `--since <date>` limits the range, `--json` prints the data for scripts.
* To get a version back by date, pass its snapshot date to `restore`: `chronocopy restore --date 2026-12-05T09:30 --to ~/Restore dev/chronocopy/src/main.rs`.
* Large current-only files are listed too, marked `current only`: their size and mtime history is known, but only the newest copy can be restored.
* Snapshots removed by `cleanup` are gone from the history, so the first row may be newer than the file.

`cleanup` keeps every snapshot younger than N days, however many were taken per day, plus the newest snapshot older than N days. So every date within the last N days stays restorable even when backups are rare, and the newest snapshot is never deleted.

**Purge.** `purge` is the only way to delete data from the NAS before its retention period ends. It rewrites this host’s snapshots only, like `cleanup`; stored files are deleted when no host refers to them. It takes the same `<source>/<glob>` patterns, e.g. `chronocopy purge 'old-project/**'` or `chronocopy purge 'dev/**/*.log'`. It prints every matching path, the number of snapshots touched and the space freed, then asks you to type `purge` to confirm; `--dry-run` stops after the list, and `--yes` skips the prompt for scripts. It rewrites the affected manifests and the inventory (atomically, under the cleanup lock), then deletes objects and `current/` copies that nothing refers to any more. If a pattern still matches files in a configured source, `purge` warns that the next backup will copy them again.

**Status output.** `status` scans the sources by metadata only (no hashing) and reads the manifests on the NAS, so it needs no walk of the NAS. The remote total is larger than the local one because it also holds older versions and files deleted locally:

```
Local sources               files      size   pending
  dev   ~/Development      12,340    4.2 GB   38 files, 120 MB
  docs  ~/Documents         2,115    1.9 GB   none
  total                    14,455    6.1 GB

NAS  /Volumes/backup/chronocopy  (host csaba-mbp)
  latest snapshot           2026-12-20 14:30     6.0 GB
  older versions (history)                       2.3 GB
  deleted files (kept)                           0.8 GB
  other hosts                                    3.5 GB
  repository total                              12.6 GB
  NAS free space                                 1.2 TB
  oldest snapshot           2026-09-21 (90 days)
  dedup ratio                                    3.4x

Scheduler  installed and loaded  (~/Library/LaunchAgents/com.chronocopy.backup.plist)
```

Sizes come from the manifests: each stored file counts once, even when several snapshots or hosts share it. `--json` prints the same data for scripts.

**Dedup ratio.** For this host's history files (`object` store; large current-only files keep no history and are left out): the bytes that every snapshot refers to, added up as if each snapshot were a full copy, divided by the bytes actually stored once. One snapshot with two identical files gives 2.0; no history files give no ratio. `snapshots` and `status` report it as `dedup` with `logical_bytes`, `unique_bytes` and `ratio`.

**Freshness.** The newest snapshot is the last time a backup found something to write: a run that changes nothing writes no snapshot, so on a host whose files rarely change its age can exceed the time since the last successful run. `--max-age` should therefore be longer than the longest stretch without changes. Both commands report `freshness` (`latest`, `age_seconds`, `max_age_seconds`, `stale`); with `--max-age`, a stale result also prints a warning and exits 5, and without it nothing changes.

## Safety

- **Locking.** `backup` and `cleanup` take `locks/<host>.lock`, created atomically and holding host, pid and start time. `cleanup` also takes a repository-wide lock, because it deletes shared files. A lock of this host whose process is not a running chronocopy process on this Mac (the test `ps` uses for `stale`) was left by a crashed run: `backup`, `cleanup` and `purge` replace it by themselves and warn (exit code 2), so scheduled runs are not blocked after a crash. The same goes for a lock that stays empty for a second, which a run killed right after creating it leaves. A lock of another host, of a live process, or one that says something else, is never replaced that way. A `backup` that finds nothing to change still corrects an inventory that is behind the newest snapshot. `--break-lock` clears any lock. `--break-lock` on `backup` also clears the repository-wide lock, so look at `chronocopy ps` first: it shows whether the owner of a lock is still running. Each command creates its own lock first and only then looks for the other one, so two commands starting at once cannot both proceed. `purge` locks like `cleanup`.
- **Plain terminal output.** File names come from the sources and from the manifests of other hosts, so text output, warnings and errors show control characters (such as escape codes and line breaks) in a name as `?`. `--json` keeps the name as it is.
- **Atomic writes.** Every object, current copy, manifest and inventory is written to `tmp/` and renamed into place, so a dropped network connection never leaves a half-written file under a real name. Each file is flushed to the share before it is renamed. A share that is full, over a quota or failing reports that only when the data is flushed, and only once: so a flush that failed with such an error is an error of the write and is never tried again in another way, because the second try would report success for data that was lost. Only a refusal of the flush itself, such as the full sync that macOS asks of an SMB mount, falls back to a plain `fsync`. A temporary file that is not renamed into place is closed before it is deleted, because a share that has just refused its data also refuses to delete a file that is still open, and the file would stay in `tmp/`.
- **Verify on write.** Bytes are hashed while copying; the object is only renamed into place if the hash matches.
- **Publish order.** A run stores every file first (objects and `current/` copies), then confirms that each file it wrote this run is visible on the share with the recorded size, then writes the snapshot manifest, then the inventory. If a file is not there, no snapshot is written. The invariant: every file that a published snapshot names exists with the recorded size, apart from a `current/` copy that an interrupted run replaced (see above). So a run killed at any point (SIGKILL, power loss, a dropped share) leaves either no new snapshot or a complete one; the worst leftovers are files in `tmp/`, stored files that nothing refers to yet, and an inventory one snapshot behind, which the next run corrects (`cleanup` removes the first two). Manifests and the inventory carry a zstd checksum, so a truncated or damaged one is refused, never half-read. Snapshot and inventory writes also sync their folder, as far as the share allows.
- **Mount check.** Every command refuses to run if `repo.toml` is missing, so an unmounted share never gets a fresh backup written to the local disk under `/Volumes`.
- **Manifests are not trusted.** Several Macs write to the share, so absolute paths and `..` in a manifest are rejected, and `restore` never follows a symlink below `--to`.
- **Restore never touches the originals.** It always writes into the required `--to` folder, never into the source folders, and skips files that already exist there unless `--overwrite` is given. It refuses a `--to` folder inside a backed-up source, so a restore is not backed up as new data.
- **Deleting is explicit.** Nothing is ever removed from the NAS except by `cleanup` (after the retention period) or `purge` (on request, with confirmation). Both have `--dry-run` to show the list first.

## LLM-friendly usage

chronocopy should be easy for an AI agent such as Claude to run safely: it can discover the commands, read results as JSON, and never delete anything by accident.

**Docs for agents.**

- `llms.txt` in the repository root, in the [llmstxt.org](https://llmstxt.org/) format: an H1 with the name, a one-paragraph blockquote summary, short notes on the safety rules, and H2 sections linking to the Markdown docs (commands, config, JSON output, recipes).
- `llms-full.txt` next to it, our own convention (not part of the llmstxt.org format): the whole reference in one file, so an agent can load it in one read. It holds every command and flag, the config schema with defaults, the JSON schemas, exit codes and worked examples.
- Both files are generated from the `clap` definitions and the config and output types by a test (`UPDATE_DOCS=1 cargo test` rewrites them), and CI fails if they are out of date, so the docs always match the binary. Writing into `site/` belongs to stage 2.
- `chronocopy llm-guide` prints `llms-full.txt` for the installed version, so an agent on a machine without the repo still gets the right reference. `chronocopy help --all` prints every command’s help in one go.

**Machine-readable output.** `--json` on `snapshots`, `ls`, `versions`, `status`, `diff`, `check`, `backup`, `cleanup --dry-run`, `purge --dry-run`, `ps`, `schedule status` and `schedule log` prints one JSON document on stdout; warnings and progress go to stderr. Each document starts with `"schema": "chronocopy.<command>/1"`. The schema names of `snapshots` and `repo init` are still `chronocopy.list/1` and `chronocopy.init/1`. Fields are only ever added within a schema version; a breaking change bumps it. Sizes are in bytes and times in ISO 8601 with the offset.

**Exit codes.**

| Code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | Error, nothing changed (bad usage, bad config, NAS unreachable, lock held) |
| 2 | Finished with warnings (skipped files, missing source carried forward) |
| 3 | `check` found missing or damaged data |
| 4 | A confirmation was needed but not given |
| 5 | `snapshots` or `status` was given `--max-age` and the newest snapshot is older than that, or there is none |

This table is the contract: a code is never renumbered or reused, new meanings only get new numbers, and one `Exit` type in the code is the only place that lists them. When two apply, the more specific wins: 5 and 3 over 2.

**Non-interactive safety.**

- chronocopy never prompts when stdin is not a terminal. A command that would ask for confirmation exits with code 4 and a message naming the flag to add.
- Destructive commands, `purge` and `cleanup`, need an explicit `--yes` when run without a terminal. Agents should run them with `--dry-run --json` first, show the result to the person, and only then repeat with `--yes`.
- `restore` is safe by design (it only writes into `--to`), so it needs no confirmation.

**Actionable errors.** Every error says what failed, why, and what to do next, e.g. `error: share smb://csaba@nas.local/backup not reachable after 3 tries (timeout 30s). Check that the NAS is on, or run with --no-mount if it is already mounted.` With `--json`, errors are a JSON object with `code`, `message` and `hint`, printed on stdout.

**Agent skill (optional).** A `skills/chronocopy/SKILL.md` file in the repository, in the Claude skill format, that people can install. Its recipes:

1. Restore the previous version of a file: `versions <path> --json`, pick `~1`, `restore --version ~1 --to <dir> <path>`.
2. See what changed since the last backup: `diff --json`.
3. Find when a file changed: `versions <pattern> --json`.
4. Free space on the NAS: `status --json`, then `cleanup --keep-days N --dry-run --json`, confirm with the person, then `cleanup --keep-days N --yes`.
5. Check the backup is healthy: `check --quick --json`, then a full `check` if anything is reported.

## Website (chronocopy.app)

A static Astro site (TypeScript) at chronocopy.app, living in a `site/` folder of the main repository and deployed to GitHub Pages by GitHub Actions.

**Pages.**

| Page | Content |
| --- | --- |
| Home | Diff dial logo, one-line pitch, the three promises (only diffs are copied, every version is kept, restore by date or version), a short terminal demo, download button |
| Features | Multiple sources and patterns, diff before copying, remote inventory, history plus large-file handling, SMB auto-mount, status sizes |
| Install | Download from GitHub Releases, checksum check, the one-time `xattr` step until the binary is notarized, first config and `repo init` |
| Commands | Reference for every command and flag, generated from the CLI |
| Restore recipes | Previous version of a file, a folder at a date, deleted files, a whole Mac |
| For AI agents | The LLM guide, links to `/llms.txt` and `/llms-full.txt`, the agent skill |
| FAQ and comparison | chronocopy vs Time Machine vs rsync: what each copies, history, large files, NAS support, restore options |

**One source for the docs.** The command reference, config reference, `llms.txt` and `llms-full.txt` are generated from the Rust code into `site/src/content/generated/`. The site renders them, and serves `llms.txt` and `llms-full.txt` at the site root, which is where agents look first. CI fails if the generated files are stale, so the site and `chronocopy --help` can never drift. Each docs page also gets a plain `.md` version at the same URL, as llmstxt.org suggests. Astro’s Starlight docs theme fits the reference and recipe pages; the home page is a custom Astro page.

**Same repo, `site/` folder (recommended).** A CLI change and its docs land in one pull request, the generated files need no cross-repo sync, and there is one place for issues. A separate repo only pays off if the site grows its own contributors or release cycle; it can be split out later without changing the domain.

**Hosting and deploy.** GitHub Pages, deployed by a `site.yml` workflow on pushes to `main` that touch `site/` or the generated docs, and on every release tag (so download links and version numbers update). Custom domain chronocopy.app through a `CNAME` file and DNS records at the registrar. `.app` domains only work over HTTPS, which GitHub Pages provides with its free certificate. Cloudflare Pages is the alternative if preview deploys per pull request become important.

**Download.** At build time the site reads the latest GitHub Release and shows the version, file size and SHA-256 next to the download button, with a link to all releases. A Homebrew tap (`brew install csaba/tap/chronocopy` or similar) is added to the Install page once it exists in stage 2.

**SEO and sharing.** A title and description per page, canonical URLs, `sitemap.xml` and `robots.txt` (Astro sitemap integration), and a 1200x630 social preview image built from the Diff dial logo and the tagline, used for Open Graph and Twitter cards. The favicon comes from the same logo.

## Build, release and roadmap

**Stack.** Rust (stable), with `clap` for the CLI, `serde` + `toml` + `serde_json` for config and manifests, `globset` for patterns, `ignore` for `.gitignore` files, `walkdir` for scanning, `blake3` for hashing, `zstd` for manifest compression, `chrono` for dates, core-foundation for the NetFS mount, ctrlc for clean Ctrl-C handling, `ratatui` for the terminal window, and `anyhow` for errors. MIT licence.

**CI.** GitHub Actions runs `cargo fmt --check`, `cargo clippy` and `cargo test` on macOS and Linux for every pull request. A separate `smb` job runs the tests in `tests/smb/` against a real Samba server (see Tests). CI and the release workflow cache Cargo dependencies; the weekly run also fills the caches that pull requests read from `main`.

**Versions.** `version` in `Cargo.toml` is the only version number (SemVer; `0.0.0` means never released). `chronocopy --version` prints it with the commit, commit date and target, and manifests and `repo.toml` record which version wrote them. `CHANGELOG.md` follows Keep a Changelog and has a section for the current version.

**Release.** A push to `main` that raises the version to one without a release runs the checks, builds `aarch64-apple-darwin` and `x86_64-apple-darwin`, joins them with `lipo` into one universal binary, signs it ad hoc (see Scheduling), packs `chronocopy-<version>-macos-universal.tar.gz` with a SHA-256 checksum, creates the tag `v<version>` and publishes a GitHub Release with that changelog section as notes. The workflow can also be started by hand to retry a failed run. Code signing and notarization are stage 2 (they need an Apple Developer account); until then users run `xattr -d com.apple.quarantine chronocopy` once, or install with Homebrew.

**Stages.**

1. Stage 1: config, `repo init`, `backup`, `diff`, `status`, `check`, `cleanup`, `snapshots`, `ls`, versions, purge, `restore`, --json output, llms.txt and llms-full.txt, CI and releases. The agent skill and the chronocopy.app website can follow in stage 2.
2. Stage 2: a Homebrew tap, signing and notarization.
3. Later ideas: notifications, a `mount` helper for SMB, thinned retention (keep one per week or month beyond N days).

## Implementation notes

Details to settle in code, so the build in Claude Code starts from the same rules.

**Suggested crate layout** (library plus thin CLI, so the core is testable). The modules are grouped into `domain` (pure rules), `infra` (files, network, system calls), `commands` and `cli`; dependencies only point from `cli` through `commands` to `infra` and `domain`:

| Module | Responsibility |
| --- | --- |
| `config` | Load TOML, expand `~`, compile globs, parse sizes, resolve host name |
| `repo` | Open/init the repository, path helpers, atomic writes, copy-and-hash |
| `lock` | Host lock and repository-wide cleanup lock |
| `manifest` | Snapshot and entry types, zstd JSON encode/decode, list and resolve snapshots by date |
| `mount` | Connect to the SMB share and disconnect |
| `scan` | Walk sources with directory pruning |
| `plan` | Compare scan with inventory: added, modified, unchanged, deleted, bytes to transfer |
| `backup`, `status`, `check`, `cleanup`, versions, `restore` | One module per command |
| `main` | `clap` CLI and output formatting |

**Rules:**

- **Patterns.** A pattern without `/` matches at any depth (`node_modules` equals `**/node_modules`); a leading `/` anchors it to the source root; `*` never crosses `/`. Global excludes are added to each source’s excludes. An excluded directory is not entered at all.
- **Gitignore.** The `ignore` crate’s gitignore matcher reads git’s syntax; `domain::pattern` stays the only place that decides what is selected.
- **Sizes.** `KB`/`MB`/`GB` are powers of 1000, `KiB`/`MiB`/`GiB` powers of 1024, a bare number is bytes. A file is large when its size is over the limit for its lowercase extension, else over `default_limit`.
- **Host name.** Defaults to the machine’s host name without `.local`, with characters other than letters, digits, `-`, `_` and `.` replaced by `-`.
- **Missing source folder.** A missing, unmounted, unreadable or unexpectedly empty source root is skipped with a warning and its previous entries are carried forward unchanged, so it never looks like everything was deleted. Non-zero exit code; `--strict` makes it an error.
- **Symlinks** are skipped in stage 1; files with non-UTF-8 names are skipped with a warning.
- **Hash before copy.** For history files, hash the local file first and skip the copy if the object already exists. If the hash changes during the copy, warn and keep the previous entry.
- **Unreadable files** are reported as warnings and keep their previous entry, so a permission error never deletes history.
- **No-change runs** write no snapshot.
- **Inventory fallback.** If `inventory/<host>.json.zst` is missing, use the newest snapshot of that host.
- **Backup and cleanup together.** `backup` refuses to start while the cleanup lock exists; `cleanup` refuses while any host lock exists, so it never deletes a file a running backup just wrote.
- **Retention.** One period in days for everything. `cleanup` deletes this host’s snapshots older than N days except the newest of those, then deletes every object that no remaining snapshot of any host refers to, since objects are shared across hosts.
- **Deleted vs no longer backed up.** For each inventory entry missing from the scan, `backup` checks whether its source is still configured and whether the path still exists locally. Source gone from the config, or file still on disk but now excluded or gitignored: “no longer backed up”, no tombstone. Otherwise the file was deleted: a tombstone goes into the snapshot’s `deleted` list and is carried forward by every later `backup`; a file that comes back is dropped from the list. Only `cleanup` expires tombstones, rewriting the kept manifests and the inventory, so `--keep-days` can override the configured period. Tombstones of a source that was removed from the config are carried forward too. Tombstones count as references, so `cleanup` never removes a deleted file’s object or `current/` copy before its time.
- **Status sizes.** Computed from manifests: local size from the scan, latest snapshot size, history = unique objects not in the latest snapshot, plus data kept only by tombstones of deleted files, plus other hosts’ unique data. NAS free space from `statvfs` on the repository path.
- **Date resolution.** Ids are UTC; user input and output are local time. A bare date means the end of that day in local time; \~N indexes count back from the newest; `latest` is accepted too.
- **Restore.** Sets each file’s modification time and permissions from the manifest; folders get default permissions. It writes only inside the `--to` folder, as `<dir>/<source>/<path>`. Filters use the same glob rules as the config patterns. Restoring in place is left out on purpose. Files restored from `current/` are counted and named in the output.

**Tests.** An end-to-end test with temporary folders: back up, change and delete files, back up again, then restore the first snapshot and compare contents, plus unit tests for patterns, sizes, retention and date resolution.

**Tests against a real SMB server.** `tests/smb/` runs the real binary against a Samba container, on Linux only: the share is mounted with `mount -t cifs` and configured as `repo`. The tests start, pause, kill and fill the server themselves, and look at what reached it on the server's own disk. They are `#[ignore]`d, so plain `cargo test` needs no Docker, and the `smb` CI job runs them with `--ignored`; a missing Docker, `sudo` or cifs client fails them instead of skipping them. They cover a backup and restore round trip, a lock seen from a second client, large files whose names differ only in case (on Samba's case-insensitive default), a server that goes away or stops answering mid-backup, a share that is full (also with room for the files but not the snapshot), Ctrl-C, a second Ctrl-C and `SIGKILL`. After each failure there is no snapshot, no half-written file under a real name, and the next run finishes the job. **Not covered:** the `[smb]` mount itself (NetFS, soft mount, unmount, leftover mounts) is macOS only and has no test against a real server; `tests/e2e.rs` only checks that an unreachable share fails cleanly.
