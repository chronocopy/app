# Changelog

All notable changes to chronocopy are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.0.1] - 2026-12-20

First release.

### Added

- Backup of several folders to one repository on a mounted share, with gitignore-style include and
  exclude patterns. Only new and changed files are copied, and identical content is stored once.
- File permissions are recorded and restored. A permission change alone is recorded without copying.
- A snapshot per run. `list`, `ls` and `versions` show the history; `restore` brings back files by
  date, by version or after deletion, into a folder you choose.
- `--progress` on `backup`, `restore` and `check`: the total percentage, a line per file and, on a
  terminal, the progress of the current file.
- `diff` and `status` show what would be copied and how much space the backup uses.
- Large files keep one current copy instead of history.
- `cleanup` with a retention period that keeps every date of the window restorable, `purge` to remove
  files from all history, and `check` to verify the stored data.
- Connects to an SMB share by itself on macOS, without putting the password on a command line.
- `--json` on every command, documented exit codes, `llm-guide`, `llms.txt` and `llms-full.txt`.
- `config init` writes a starter config file to edit, and never overwrites one.

### Known limitations

- Connecting to an SMB share by itself has not been tried against a real NAS yet. Backing up to an
  already mounted folder has.
- The program is not signed or notarized, so macOS needs one `xattr` command after a download by
  browser.
- File owner and group, extended attributes, symbolic links and empty folders are not backed up.
