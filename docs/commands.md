# Commands

This page lists every command that chronocopy offers, together with the same help text that you get in the terminal when you run `chronocopy help <command>`.

## `chronocopy`

```text
Back up folders to a NAS share with dated snapshots, and restore any file as it was

Usage: chronocopy [OPTIONS] <COMMAND>

Commands:
  backup       Copy new and changed files, and write a snapshot
  diff         Show what the next backup would copy, without changing anything
  status       Compare local sizes with what is on the NAS
  check        Re-hash the stored files and report, or repair, missing or damaged ones
  cleanup      Delete history older than the retention period
  compress     Keep only the last snapshot of each older day
  purge        Remove matching files from every snapshot of this host
  snapshots    List the snapshots of this host
  ls           List files as they were at a date
  versions     Show when matching files changed
  changes      Show what changed between two snapshots; by default what the last backup did
  restore      Copy files as they were into a folder; originals are never touched
  ps           Show other chronocopy runs, on this Mac and on the NAS
  ui           Browse, restore, back up and check in a full-screen window; needs a terminal
  repo         Work with the repository
  schedule     Run `backup` on a schedule with launchd
  config       Work with the config file
  completions  Print the script that makes Tab complete commands and flags in a shell
  llm-guide    Print the reference for AI agents
  help         Print help for a command

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help

  -v, --version
          Print version
```

## `chronocopy backup`

```text
Copy new and changed files, and write a snapshot

Usage: chronocopy backup [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --dry-run
          Show what would happen and change nothing; same as `diff`

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --rehash
          Hash every file instead of trusting size and modification time

      --json
          Print the result as one JSON document on stdout

      --strict
          Fail if a source folder is missing or unreadable

      --break-lock
          Clear a lock left by a crashed run; look at `chronocopy ps` first

      --no-progress
          Do not show the percentage and each file on stderr while it runs

      --timestamp
          Print the start time on stderr first and show no progress, for log files

      --maintain [<HOUR>]
          Then run `compress` once a day and `cleanup` once a week, from this hour on (9 if none is given); both delete without asking

  -h, --help
          Print help
```

## `chronocopy diff`

```text
Show what the next backup would copy, without changing anything

Usage: chronocopy diff [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --rehash
          Hash every file instead of trusting size and modification time

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --strict
          Fail if a source folder is missing or unreadable

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy status`

```text
Compare local sizes with what is on the NAS

Usage: chronocopy status [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --max-age <DURATION>
          Exit with code 5 if the newest snapshot is older than this, such as 26h or 2d. A backup that finds nothing to change writes no snapshot, so use more than your longest stretch without changes

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy check`

```text
Re-hash the stored files and report, or repair, missing or damaged ones

Usage: chronocopy check [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --quick
          Only check that each file exists with the right size

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --repair
          Copy missing and damaged files again from those on this Mac that still have the same content

      --break-lock
          Clear a lock left by a crashed run; look at `chronocopy ps` first

      --json
          Print the result as one JSON document on stdout

      --no-progress
          Do not show the percentage and each file on stderr while it runs

  -h, --help
          Print help
```

## `chronocopy cleanup`

```text
Delete history older than the retention period

Usage: chronocopy cleanup [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --keep-days <N>
          Days of history to keep [default: retention.keep_days]

      --dry-run
          Show what would happen and change nothing

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

      --yes
          Needed when there is no terminal; with one, cleanup does not ask

      --sweep
          Also remove files left by interrupted runs; lists the whole repository, which can take minutes

      --break-lock
          Clear locks left by crashed runs; look at `chronocopy ps` first

  -h, --help
          Print help
```

## `chronocopy compress`

```text
Keep only the last snapshot of each older day

Usage: chronocopy compress [OPTIONS]

Options:
      --after-days <N>
          Days before today that keep every snapshot [default: retention.compress_after_days]

      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --dry-run
          Show what would happen and change nothing

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

      --yes
          Needed when there is no terminal; with one, compress does not ask

      --break-lock
          Clear locks left by crashed runs; look at `chronocopy ps` first

  -h, --help
          Print help
```

## `chronocopy purge`

```text
Remove matching files from every snapshot of this host

Usage: chronocopy purge [OPTIONS] <PATTERNS>...

Arguments:
  <PATTERNS>...
          What to remove, as <source>/<glob> or a real path

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --exclude <PATTERN>
          Keep these, as <source>/<glob> or a real path

      --dry-run
          Show what would happen and change nothing

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

      --yes
          Do not ask for confirmation; needed when there is no terminal

      --break-lock
          Clear locks left by crashed runs; look at `chronocopy ps` first

  -h, --help
          Print help
```

## `chronocopy snapshots`

```text
List the snapshots of this host

Usage: chronocopy snapshots [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --host <NAME>
          Read the snapshots of this host instead of your own; `repo hosts` lists them

      --max-age <DURATION>
          Exit with code 5 if the newest snapshot is older than this, such as 26h or 2d. A backup that finds nothing to change writes no snapshot, so use more than your longest stretch without changes

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy ls`

```text
List files as they were at a date

Usage: chronocopy ls [OPTIONS] [PATTERNS]...

Arguments:
  [PATTERNS]...
          Files, as <source>/<glob> or a real path; a folder means everything below it

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --host <NAME>
          Read the snapshots of this host instead of your own; `repo hosts` lists them

      --date <DATE>
          Snapshot: 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

      --version <~N>
          Version of each file instead of a snapshot: ~0 is the newest; quote it, as in '~1'

      --deleted
          The last version of kept deleted files instead

      --level <N>
          Add up the files by folder, N deep, instead of listing them; 0 shows only totals

      --exclude <PATTERN>
          Leave these out, as <source>/<glob> or a real path

  -h, --help
          Print help
```

## `chronocopy versions`

```text
Show when matching files changed

Usage: chronocopy versions [OPTIONS] <PATTERNS>...

Arguments:
  <PATTERNS>...
          Files, as <source>/<glob> or a real path

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --host <NAME>
          Read the snapshots of this host instead of your own; `repo hosts` lists them

      --all
          Also show snapshots where nothing changed

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

      --since <DATE>
          Only from this date on

      --exclude <PATTERN>
          Leave these out, as <source>/<glob> or a real path

  -h, --help
          Print help
```

## `chronocopy changes`

```text
Show what changed between two snapshots; by default what the last backup did

Usage: chronocopy changes [OPTIONS] [PATTERNS]...

Arguments:
  [PATTERNS]...
          Files, as <source>/<glob> or a real path; a folder means everything below it

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --host <NAME>
          Read the snapshots of this host instead of your own; `repo hosts` lists them

      --from <DATE>
          Older snapshot: 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N, counted from the newest [default: the one before --to]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

      --to <DATE>
          Newer snapshot, in the same forms [default: latest]

      --exclude <PATTERN>
          Leave these out, as <source>/<glob> or a real path

  -h, --help
          Print help
```

## `chronocopy restore`

```text
Copy files as they were into a folder; originals are never touched

Usage: chronocopy restore [OPTIONS] --to <DIR> [PATTERNS]...

Arguments:
  [PATTERNS]...
          Files, as <source>/<glob> or a real path; a folder means everything below it

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --host <NAME>
          Read the snapshots of this host instead of your own; `repo hosts` lists them

      --date <DATE>
          Snapshot: 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

      --version <~N>
          Version of each file instead of a snapshot: ~0 is the newest; quote it, as in '~1'

      --deleted
          The last version of kept deleted files instead

      --to <DIR>
          Target folder

      --overwrite
          Replace files that already exist in the target folder

      --dry-run
          Show what would happen and change nothing

      --no-progress
          Do not show the percentage and each file on stderr while it runs

      --exclude <PATTERN>
          Leave these out, as <source>/<glob> or a real path

  -h, --help
          Print help

Say which state to restore with --date, --version or --deleted.

Examples:
  chronocopy restore --date latest --to ~/Restore 'docs/reports'
  chronocopy restore --version '~1' --to ~/Restore ~/Documents/budget.xlsx

zsh reads an unquoted ~1 as a folder of its own, so keep the quotes around '~1'.
```

## `chronocopy ps`

```text
Show other chronocopy runs, on this Mac and on the NAS

Usage: chronocopy ps [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy ui`

```text
Browse, restore, back up and check in a full-screen window; needs a terminal

Usage: chronocopy ui [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy repo`

```text
Work with the repository

Usage: chronocopy repo [OPTIONS] <COMMAND>

Commands:
  init       Create the repository on the NAS
  hosts      List the hosts that have backups in the repository
  speedtest  Measure how fast the NAS takes and gives back one large file and 1,000 small ones

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy repo init`

```text
Create the repository on the NAS

Usage: chronocopy repo init [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy repo hosts`

```text
List the hosts that have backups in the repository

Usage: chronocopy repo hosts [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy repo speedtest`

```text
Measure how fast the NAS takes and gives back one large file and 1,000 small ones

Usage: chronocopy repo speedtest [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --size <SIZE>
          Size of the large file; the small ones add up to the same

          [default: 100MB]

      --count <N>
          Rounds to run, 1 to 8

          [default: 2]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --break-lock
          Clear a lock left by a crashed run; look at `chronocopy ps` first

      --json
          Print the result as one JSON document on stdout

      --no-progress
          Do not show the percentage and each file on stderr while it runs

  -h, --help
          Print help
```

## `chronocopy schedule`

```text
Run `backup` on a schedule with launchd

Usage: chronocopy schedule [OPTIONS] <COMMAND>

Commands:
  install    Write and load the launchd agent; installing again replaces it
  uninstall  Unload and remove the launchd agent
  status     Show whether the launchd agent is installed and loaded
  log        Show the output of the scheduled runs, the newest 5 by default

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy schedule install`

```text
Write and load the launchd agent; installing again replaces it

Usage: chronocopy schedule install [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --every <N>
          Hours between runs: 1, 2, 3, 4, 6, 8, 12 or 24

          [default: 1]

      --maintain [<HOUR>]
          Also run `compress` once a day and `cleanup` once a week, from this hour on (9 if none is given); both delete without asking

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --dry-run
          Show what would happen and change nothing

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy schedule uninstall`

```text
Unload and remove the launchd agent

Usage: chronocopy schedule uninstall [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy schedule status`

```text
Show whether the launchd agent is installed and loaded

Usage: chronocopy schedule status [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy schedule log`

```text
Show the output of the scheduled runs, the newest 5 by default

Usage: chronocopy schedule log [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

  -n, --runs <N>
          Show the newest N runs

      --all
          Show every run

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --failed
          Only runs that ended in an error

      --json
          Print the result as one JSON document on stdout

      --follow
          Keep printing new output until interrupted

  -h, --help
          Print help
```

## `chronocopy config`

```text
Work with the config file

Usage: chronocopy config [OPTIONS] <COMMAND>

Commands:
  init      Write a starter config file to edit; never overwrites one
  path      Print where the config file is
  edit      Open the config file in an editor, then check it
  reveal    Show the config file in Finder
  check     Validate the config and print what it resolves to
  evaluate  List the files the config selects, with their sizes, as the next backup would see them

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy config init`

```text
Write a starter config file to edit; never overwrites one

Usage: chronocopy config init [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy config path`

```text
Print where the config file is

Usage: chronocopy config path [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy config edit`

```text
Open the config file in an editor, then check it

Usage: chronocopy config edit [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --editor <CMD>
          Editor command [default: $VISUAL, $EDITOR, then nano, mcedit or vi]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy config reveal`

```text
Show the config file in Finder

Usage: chronocopy config reveal [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy config check`

```text
Validate the config and print what it resolves to

Usage: chronocopy config check [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --connect
          Also connect to the NAS and check that the repository is writable

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy config evaluate`

```text
List the files the config selects, with their sizes, as the next backup would see them

Usage: chronocopy config evaluate [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --level <N>
          Add up the files by folder, N deep, instead of listing them; 0 shows only totals

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy completions`

```text
Print the script that makes Tab complete commands and flags in a shell

Usage: chronocopy completions [OPTIONS] <SHELL>

Arguments:
  <SHELL>
          Shell to write the script for

          [possible values: bash, elvish, fish, powershell, zsh]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy llm-guide`

```text
Print the reference for AI agents

Usage: chronocopy llm-guide [OPTIONS]

Options:
      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --json-formats
          Print the formats of the `--json` documents instead, which the reference leaves out

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

## `chronocopy help`

```text
Print help for a command

Usage: chronocopy help [OPTIONS] [COMMAND]...

Arguments:
  [COMMAND]...


Options:
      --all
          Print the help of every command

      --config <FILE>
          Config file [default: ~/.config/chronocopy/config.toml]

      --no-mount
          Use an existing mount of the SMB share instead of connecting

      --json
          Print the result as one JSON document on stdout

  -h, --help
          Print help
```

