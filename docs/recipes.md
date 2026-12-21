# Recipes

This page collects the tasks that people most often want to carry out with chronocopy. Files are
selected with a `<source>/<glob>` pattern, and you should always put these patterns in quotes so that
your shell does not expand them before chronocopy gets to see them.

## Get back the previous version of a file

Start by looking at the versions that exist for the file, and then restore the one just before the
newest into a folder of your choice.

```bash
chronocopy versions 'dev/project/src/main.rs'
chronocopy restore --version '~1' --to ~/Restore 'dev/project/src/main.rs'
```

## Restore a folder as it was on a date

When you remember that everything in a folder was still fine on a particular day, you can ask for it
exactly as it looked back then.

```bash
chronocopy restore --date 2026-12-01 --to ~/Restore 'docs/reports'
```

## Restore every PDF

Patterns can reach through all the subfolders of a source, which makes it easy to collect every file of
one type from the newest backup.

```bash
chronocopy restore --date latest --to ~/Restore 'docs/**/*.pdf'
```

## Get back deleted files

The first command shows you which files have been deleted since they were backed up, and the second one
brings back the one that you are looking for.

```bash
chronocopy ls --deleted
chronocopy restore --deleted --to ~/Restore 'docs/old-notes.md'
```

## Restore a whole Mac

If you are moving to a new machine, first make sure that the config file on the new Mac uses the same
`host` name as the old one did, and then restore everything from the latest backup.

```bash
chronocopy restore --date latest --to ~/Restore
```

## See what changed since the last backup

This shows what the next backup would copy, without actually copying anything.

```bash
chronocopy diff
```

## Back up automatically

This installs a launchd agent that runs the backup every 4 hours. The second command shows whether the
agent is installed and loaded, the third shows what the runs did (`--failed` keeps only the ones that ended in
an error), and the fourth removes the agent again. Leave out `--every` to back up every hour.

```bash
chronocopy schedule install --every 4
chronocopy schedule status
chronocopy schedule log --failed
chronocopy schedule uninstall
```

## See why the NAS is busy

This lists the other chronocopy processes on this Mac, and the computers that are backing up or deleting
old data right now.

```bash
chronocopy ps
```

## Find when a file changed

You do not need to know exactly where a file is in order to look up its history, because a pattern will
find it in any source and any folder.

```bash
chronocopy versions '*/**/budget.xlsx'
```

## Check that backups are recent

This exits with code 5 when the newest snapshot is older than 26 hours, or when there is none, and with 0
otherwise. It reads only the manifests, so it is much quicker than `status`, which also scans your folders.
A backup that finds nothing to change writes no snapshot, so use a period longer than your longest stretch
without changes. The JSON has `freshness` and the `dedup` ratio.

```bash
chronocopy snapshots --max-age 26h --json
echo $?
```

## Free space on the NAS

Check how much space the backup is using, then preview what a cleanup with a shorter retention period
would remove, and run it for real once you are happy with the list.

```bash
chronocopy status
chronocopy cleanup --keep-days 60 --dry-run
chronocopy cleanup --keep-days 60
```

## Remove something from all history

Sometimes a file should never have been backed up in the first place. The `purge` command removes it
from every snapshot, and it is a good habit to do a dry run before the real one.

```bash
chronocopy purge 'dev/**/*.log' --dry-run
chronocopy purge 'dev/**/*.log'
```

## Check that the backup is healthy

Both checks read every snapshot manifest and inventory and verify its checksum. The quick check only
confirms that the stored files exist and have the right size, while the full check reads their content as
well, so it takes considerably longer.

```bash
chronocopy check --quick
chronocopy check
```
