# Recipes

This page collects the tasks that people most often want to carry out with chronocopy. Files are
selected with a `<source>/<glob>` pattern, and you should always put these patterns in quotes so that
your shell does not expand them before chronocopy gets to see them. A real path inside a source, such as
`~/Documents/budget.xlsx`, works too.

## Set up for the first time

The first command writes a starter config file, which you then edit to name the NAS and the folders.
Check the file, look at what it selects, create the repository once, and make the first backup. With an
`[smb]` section, `config check --connect` also tries the connection, and it reports that there is no
repository until `repo init` has run.

```bash
chronocopy config init
chronocopy config edit
chronocopy config check
chronocopy config evaluate --level 1
chronocopy repo init
chronocopy backup
```

## See what will be backed up and where the size is

`config evaluate` lists every file that the config selects, without the NAS. With `--level` it adds them up
by folder instead, which is the quickest way to find what is worth excluding. `--level 0` shows only the
totals of each source.

```bash
chronocopy config evaluate --level 1
chronocopy config evaluate --level 3
chronocopy config evaluate
```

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

On a new machine, or when one is lost, look up the name that the old Mac had in the repository, and
restore everything from its latest backup. The `host` in the new config file does not need to change.
`snapshots`, `ls`, `versions` and `changes` take `--host` too.

```bash
chronocopy repo hosts
chronocopy restore --host old-mac --date latest --to ~/Restore
```

A real path such as `~/Documents` is looked up in the sources of this config, so use `<source>/<glob>`
patterns where the old Mac had other folders.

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

## Free space on a schedule

With `--maintain` the scheduled runs also do `compress` once a day and `cleanup` once a week, as far as
`retention` in the config says how. They do so from 09:00 on, or from the hour you give, as in `--maintain 13`;
a run that could not happen then, because the Mac slept or the NAS was out of reach, is made up by a later one. Both then delete from the NAS without asking, so look at the dry runs
first, and set it up only if the person asked for it.

```bash
chronocopy compress --dry-run
chronocopy cleanup --dry-run
chronocopy schedule install --maintain
```

## Let scheduled runs reach your folders

The first scheduled run makes macOS ask whether chronocopy may use the network volume and each protected
folder in the config, such as Documents and Desktop, and it remembers the answers. To avoid the questions,
add the program under System Settings → Privacy & Security → Full Disk Access. A permission given to
Terminal does not apply to scheduled runs. A build you made yourself asks on every run until it is signed,
and `schedule install` warns about that and names the command that fixes it.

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

## See what changed

Without options you get what the last backup did. With `--from` and `--to` you compare any two snapshots,
and patterns narrow the list. Only a change of content counts, not new permissions or a new time.

```bash
chronocopy changes
chronocopy changes --from 2026-12-01 --to 2026-12-20 'docs/reports'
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

## See what takes up space on the NAS

`ls` adds up the files of a snapshot by folder with `--level`, and with `--deleted` the deleted files that
are still kept.

```bash
chronocopy ls --level 1
chronocopy ls --deleted --level 2
```

## Free space on the NAS

Check how much space the backup is using, then preview what a cleanup with a shorter retention period
would remove, and run it for real once you are happy with the list.

```bash
chronocopy status
chronocopy cleanup --keep-days 60 --dry-run
chronocopy cleanup --keep-days 60
```

## Measure how fast the NAS is

Write and read one large file and 1,000 small ones in the repository. Both speeds are shown separately,
and the test files are deleted again. A scheduled backup that starts during the test fails as locked, and
the next one runs as usual.

```bash
chronocopy repo speedtest
chronocopy repo speedtest --size 1GB --count 4 --json
```

## Keep hourly snapshots for a week, then one a day

`compress` keeps the last snapshot of each day older than the number you give, and deletes the file
versions that only the other snapshots of that day held. Preview it first.

```bash
chronocopy compress --after-days 7 --dry-run
chronocopy compress --after-days 7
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

## Know what is not backed up

For every regular file chronocopy keeps the content, name, modification time, permissions and extended
attributes (Finder tags, comments, custom icons, resource forks). It keeps symbolic links as links, never
following them, and also empty folders and the extended attributes of folders. It does not keep:

- the owner and group of a file, the setuid, setgid and sticky bits, or the permissions of folders;
- access control lists and file flags, such as "locked" or "hidden";
- the modification times of folders and of symbolic links;
- the attributes `com.apple.provenance`, `com.apple.macl` and `com.apple.lastuseddate#PS`, which macOS
  manages, and the attributes of symbolic links and of a source folder itself;
- files whose names are not valid UTF-8, which are skipped with a warning.

A file over the size limit (100 MB unless `[large_files]` says otherwise) keeps one current copy without
history, so restoring an earlier date gives the newest copy. A source folder that is missing, unreadable or
suddenly empty is skipped with a warning and its last backup stays as it was.

## When something goes wrong

| Message | What to do |
| --- | --- |
| `no repository at …` | The share is not mounted, or `repo init` has not been run |
| `… in an older format` | Made by a 1.x version. Point the config at a new folder, run `repo init`, then `backup` |
| `… in a newer format` | Made by a later version; upgrade chronocopy on this Mac |
| `share smb://… not reachable` | Check that the NAS is on and that the `[smb]` section is right |
| `the repository is locked by …` | Look at `ps`. Add `--break-lock` only if the run that holds the lock has crashed |
| `others can read the password` | `chmod 600` the config file |
| `… is newer than the last snapshot` | A backup was interrupted; run `backup` again |
| `source … skipped` | The folder is missing or unreadable; check its path and the macOS privacy settings |
| `DAMAGED` or `MISSING` from `check` | `backup` does not repair these by itself. Run `check --repair`, which copies them again from this Mac and deletes nothing. What stays listed has no unchanged copy here; run it on the other Macs the list names |
