<h1 align="center">
  <img src="assets/chronocopy-lockup-tile.svg" alt="chronocopy" width="398">
</h1>

chronocopy is a small command-line tool that backs up the folders you choose from your Mac to a share
on your NAS, and later lets you bring back any file exactly as it was on an earlier day.

- **Only the differences are copied.** A file that has not changed since the last backup costs you
  nothing, and files with identical content are stored on the NAS only once, however many copies you
  have of them. [Large files](#large-files) are the exception: each copy of those is stored separately.
- **Every version is kept for as long as you want it.** Nothing disappears from the history until you
  decide how long is long enough and ask chronocopy to clean up the rest.
- **You can restore by date or by version,** and this works just as well for files that you have since
  deleted from your Mac.

The files on the NAS remain plain files. chronocopy does not encrypt them and does not wrap their
content in a private format of its own, so you are never locked out of your own data.

Here is what it looks like in practice. First you ask what the next backup would do, and then you let it
run:

![A terminal running chronocopy diff, which lists the new and changed files, followed by chronocopy backup, which copies them and writes a snapshot](assets/demo-backup.svg)

Later you can look at the versions of a file and bring back the one before the newest, into a folder of
your choice:

![A terminal running chronocopy versions on docs/budget.xlsx, followed by chronocopy restore --version '~1', which puts the earlier version into ~/Restore](assets/demo-restore.svg)

And at any time you can see your snapshots, and how much space your folders and the NAS are using:

![A terminal running chronocopy snapshots, which lists five backups, followed by chronocopy status, which compares the local folders with the repository on the NAS](assets/demo-status.svg)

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

chronocopy runs on macOS 11 or newer. The ready-made releases are for Apple Silicon only; on an Intel
Mac, build it from the source code as described below.

**The easiest way is [Homebrew](https://brew.sh).** This installs the latest release:

```bash
brew install chronocopy/tap/chronocopy
```

To get a newer version later, run `brew update && brew upgrade chronocopy`. If you use
[scheduled backups](#run-it-automatically), run `chronocopy schedule install` again after an upgrade,
with the same options as before.

Version 2.0.0 cannot open a repository made by version 1.x. After you upgrade from 1.x, create a new
repository in another folder with `chronocopy repo init`, point your config at it and back up again. The
[changelog](CHANGELOG.md) says more.

If you have copied `chronocopy` somewhere by hand before, remove that copy, so that it does not get in
the way of the Homebrew one, and run `chronocopy schedule install` again if you use a schedule.

**If you would rather install a release by hand,** download the
`chronocopy-<version>-macos-arm64.tar.gz` archive together with its `.sha256` file from the
[Releases](https://github.com/chronocopy/app/releases) page, and then run the following commands in
the folder where you saved them:

```bash
shasum -a 256 -c chronocopy-*.tar.gz.sha256
tar -xzf chronocopy-*.tar.gz chronocopy
xattr -d com.apple.quarantine chronocopy
sudo mv chronocopy /usr/local/bin/
```

The `xattr` line is only needed once after downloading, and it is there because the program has not
been notarized by Apple yet.

**If you would rather build it from the source code,** make sure that [Rust](https://rustup.rs) is
installed and run this in the project folder:

```bash
cargo install --locked --path .
```

Either way, you can check which version you ended up with by running `chronocopy --version`.

### Tab completion

Homebrew installs the completion scripts for zsh, bash and fish along with the program, so open a new
shell and press Tab after `chronocopy`. zsh finds the script if Homebrew's `site-functions` folder is on
its `fpath`, which `brew shellenv` and the `brew` plugin of oh-my-zsh take care of.

If you installed chronocopy some other way, write the script yourself, and write it again after an
upgrade. With oh-my-zsh:

```bash
mkdir -p ~/.oh-my-zsh/custom/completions
chronocopy completions zsh > ~/.oh-my-zsh/custom/completions/_chronocopy
exec zsh
```

## Set up

Getting started takes three steps: you write a config file, you let chronocopy check it for you, and
you create the repository that will hold your backups.

### 1. Write the config file

```bash
chronocopy config init
```

This command writes a starter file to `~/.config/chronocopy/config.toml` and fills in the name of your
Mac as the `host`. It is safe to run, because it never overwrites a file that already exists. All the
available settings are explained in [docs/config.md](docs/config.md).

The file is in a hidden folder, so use `chronocopy config edit` to open it in your editor (`$VISUAL`,
`$EDITOR`, or else nano), or `chronocopy config reveal` to show it in Finder.

Open the new file and tell chronocopy where the backup should go and which folders it should include.
A typical configuration looks like this:

```toml
repo = "/Volumes/backup/chronocopy"   # or use [smb], see below
host = "my-mac"
jobs = 4   # files copied or deleted, or snapshots read, at once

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
compress_after_days = 7
```

- **`repo`** is the place where the backup is stored. The folder that contains it must already exist
  before you continue.
- **`host`** is the name under which this Mac appears in the backup. It is worth setting it yourself,
  because the name that macOS reports can change from one network to another, and chronocopy would
  treat a new name as the start of a completely new history.
- **`jobs`** is how many files `backup` copies at the same time, from 1 to 16. It is 4 when you leave
  it out. Every file has to wait for the NAS to answer several times, so copying a few at once makes
  a backup with many small files much faster. `cleanup`, `compress` and `purge` delete that many at
  once, and commands that need every snapshot, such as `snapshots` and `versions`, read that many at
  once; `check` still reads one at a time. Like `host`, it has to stand above the first section in square brackets.
- **`[[source]]`** describes one folder that you want to back up, and you can add as many of these
  blocks as you like, as long as each one has its own unique `name`.

The include and exclude patterns work much like the ones in a `.gitignore` file. A pattern such as
`node_modules` matches at any depth, while `/build` matches only at the top of the source folder, and
a `*` never crosses a `/`. When a file matches both an include and an exclude pattern, the exclude
always wins.

#### Skipping what git ignores

A folder full of projects usually holds a lot of build output and downloaded dependencies, and each
project already lists them in its own `.gitignore`. Instead of repeating all of that in your config,
you can ask a source to obey those files:

```toml
[[source]]
name = "dev"
path = "~/Development"
exclude = [".git"]
gitignore = true
gitignore_keep = [".env*", "*.local.toml"]
```

With `gitignore = true`, every `.gitignore` inside the source applies to its own folder and everything
below it, in the same way as it does in git. The option is off unless you turn it on.

Some ignored files, such as `.env` or your local settings, are not stored in git either, so a backup
may well be the only other copy you have. List those in `gitignore_keep` and they are backed up even
though they are ignored, while `exclude` still wins over this list. The patterns match folders as well
as files, so `.env*` also keeps an ignored folder called `.env`. A file inside an ignored folder is
only kept if the list names that folder, for example `secrets/`.

Only the `.gitignore` files inside the source are read. chronocopy does not look at those in the
folders above it, at `.git/info/exclude`, at your global ignore file or at git itself, so a file that
you added to a repository with `git add --force` is skipped unless you keep it.

### 2. Check it

Before going any further, ask chronocopy to read the file and tell you whether everything in it makes
sense:

```bash
chronocopy config check
```

To see which files your `include`, `exclude` and `.gitignore` rules actually select, and how large they
are, run `chronocopy config evaluate`. It lists every file the next backup would look at, also the ones
that have not changed, and it works without the NAS.

A long list is easier to read by folder. `--level 1` adds up the first folders of each source, `--level 2`
goes one folder deeper, and `--level 0` shows only the totals:

```bash
chronocopy config evaluate --level 1
```

```
source dev  /Users/me/dev
    1.2 GB  alpha/  (340 files)
   56.0 MB  beta/  (1,204 files)
   12.4 KB  (3 files directly here)
  1,547 files, 1.3 GB

1,547 files, 1.3 GB in total
```

### 3. Create the repository

Once the check passes, create the repository. You only have to do this one time.

```bash
chronocopy repo init
```

### How fast is it?

To measure how fast the NAS takes and gives back data, run:

```bash
chronocopy repo speedtest
```

It writes one 100 MB file and reads it back, and then does the same with 1,000 files of 100 KB, as many
at a time as `jobs` says. It does this twice, shows the speeds of the large file and of the small ones
separately, and deletes the test files again. `--size 1GB` changes the size of the large file, and the
small files always add up to the same. `--count 4` runs more rounds, up to 8. No backup can run on this
Mac while the test is running.

## Every day

If you would like to know what the next backup is going to do before it does anything, run:

```bash
chronocopy diff
```

It shows you which files would be copied and how many bytes that adds up to, without changing anything
on your Mac or on the NAS. When you are ready to make the actual backup, run:

```bash
chronocopy backup
```

This copies the new and changed files and then writes a **snapshot**, which is a list of everything in
your folders as it looks at that moment. If nothing has changed since the last time, no snapshot is
written. Should you need to stop a backup, press Ctrl-C once and chronocopy will finish the files it is
working on and stop without writing a snapshot, or press it a second time if you want it to quit
immediately.

`backup`, `restore` and `check` show their progress while they run:

```bash
chronocopy backup
```

```text
[  3%]    1.2 MB  docs/photos/IMG_0412.jpg
[  4%]    310 KB  docs/notes.md  (already stored)
 37%  214/1,032 files  380.0 MB/1.0 GB  62.0 MB/s  docs/raw.dng  copying 45%
```

You will see one line for every finished file along with the total percentage, while the last line
keeps updating to show the file that is currently being processed. The progress information goes to
stderr, which means that the final report stays exactly as it would be without it. Add `--no-progress`
to turn it off; it is also off with `--json`, `--dry-run` and `backup --timestamp`.

Finally, if you are curious about how much space your backup takes up, the following command compares
the size of your folders with what is actually stored on the NAS:

```bash
chronocopy status
```

If you hear the disks of your NAS working and wonder whether chronocopy is the reason, ask it what else
is running:

```bash
chronocopy ps
```

This lists the chronocopy processes on your Mac and the locks on the NAS, which also show a backup,
cleanup, compress or purge that another computer is running. A `check`, `diff`, `status` or `restore` on another
computer takes no lock, so it is not listed. `check --repair` is the exception: it takes the same lock as a
backup, so it is listed as one.

### In a window

If you would rather look around than type paths, run:

```bash
chronocopy ui
```

![The chronocopy ui window: snapshots, folders, what the chosen snapshot holds and the versions of a file, then restoring an earlier version of budget.xlsx after a dry run, and a backup with its progress](assets/demo-ui.svg)

It fills the terminal with your snapshots, the folders of the chosen one, how many files it has, their
size and how much of it is new, and the versions of the chosen file. Move with the arrows or `j` and `k`, switch panels with `Tab`, and press `r` to restore what is
chosen: you name the target folder, see what would be restored and confirm. `2` shows the status, `3`
the diff (`d`) and the backup (`b`), and `4` the log of the scheduled runs and `check` (`c` or `C`).
`?` lists every key, `Esc` stops a running command and `q` quits. The share stays mounted while the
window is open. `cleanup`, `compress` and `purge`, which delete from the NAS, are not in it.

### Run it automatically

```bash
chronocopy schedule install
```

This writes a launchd agent that runs the backup every hour while you are logged in, and loads it. Use
`--every 4` to run it every 4 hours instead, or `--dry-run` to see the file without installing it. A run
that was due while your Mac was asleep starts when it wakes up, and the output of every run goes to
`~/Library/Logs/chronocopy.log`.

The agent runs the program that installed it with the config file that was in use, so run the command
again if you move either of them.

Run it again after an upgrade too. macOS remembers the signature of the program that was scheduled, and may
stop the next run of a new one before it writes anything to the log. `schedule status` warns about this.

#### Free space automatically

By default the scheduled runs only back up. If you also want them to free space, install the agent like this:

```bash
chronocopy schedule install --maintain
```

After the backup, a run from 09:00 on then does [`compress`](#free-space) if none has done so today, and `cleanup` if none
has in the last seven days, using the `retention` settings in your config. A setting that you leave out
leaves its command out. **Both delete from the NAS without asking**, so run them with `--dry-run` first to
see what they would remove. If another computer is using the repository, the run says so and a later one
tries again. The log shows what was removed, and it is also how chronocopy remembers when each last ran.

To choose another time, give the hour, from 0 to 23 in local time: `--maintain 13` is 13:00. It means not
before that hour, so nothing is lost when your Mac is asleep or you are away from your NAS at that moment:
the first backup that succeeds later does it, and if none does that day, one from that hour on a later day.
With `--every`, the hour cannot be later than the last run of a day; `--every 24` runs only at midnight and
needs `--maintain 0`.

Give `--maintain` again whenever you run `schedule install` again, or it is turned off.

To stop the automatic backups, run:

```bash
chronocopy schedule uninstall
```

To check that it is in place, run `chronocopy schedule status`. It says whether the agent file exists and
whether launchd has it loaded, and `chronocopy status` shows the same on its last line.

To see what the scheduled runs did, run `chronocopy schedule log`. It shows the last 5 runs; `-n 20` shows more,
`--failed` only the ones that ended in an error (the NAS was off, say), and `--follow` waits for the next run.

#### macOS asks for permission

The first scheduled run makes macOS ask whether chronocopy may use the network volume and each protected
folder in your config, such as Documents and Desktop. Click **Allow** on each; macOS remembers it. A
new version of the program is asked once again.

If the questions come back on every run, the program has no proper signature (this is the case for a
build you made yourself). `schedule install` warns about that, and this fixes it:

```bash
codesign --force --sign - --identifier com.chronocopy.cli "$(command -v chronocopy)"
```

To avoid the questions altogether, add the program under System Settings → Privacy & Security → Full
Disk Access (the `+` button). A permission you gave to Terminal does not apply to scheduled runs.

## Get files back

The `restore` command always writes into a folder that you name with `--to`, and it arranges the files
there as `<folder>/<source>/<path>`. Your original files are never written over, and if a file already
exists in the target folder, chronocopy leaves it alone unless you add `--overwrite`.

You choose the files you want with a `<source>/<pattern>` expression. Naming a folder gives you
everything inside it, and leaving the pattern out altogether gives you everything there is. Remember to
put patterns in quotes, so that your shell does not try to expand them itself.

For a file or folder inside a source you can also give its real path, such as `~/Documents/budget.xlsx`.
This works for `ls`, `versions`, `changes`, `restore` and `purge`, and for their `--exclude`. A pattern
that matches nothing is reported, even when another one matches.

To see where the space on the NAS goes, add up the files by folder with `chronocopy ls --level 1`, or
`chronocopy ls --deleted --level 1` for the deleted files that are still kept.

| What you want to do | Command |
| --- | --- |
| See which snapshots you have | `chronocopy snapshots` |
| See which files existed on a given day | `chronocopy ls --date 2026-12-01` |
| See what the last backup changed | `chronocopy changes` |
| See what changed between two days | `chronocopy changes --from 2026-12-01 --to 2026-12-20` |
| Find out when a particular file changed | `chronocopy versions 'docs/budget.xlsx'` |
| Get a folder back as it was on a given day | `chronocopy restore --date 2026-12-01 --to ~/Restore 'docs/reports'` |
| Get all your PDFs from the newest backup | `chronocopy restore --date latest --to ~/Restore 'docs/**/*.pdf'` |
| Get the version before the newest one | `chronocopy restore --version '~1' --to ~/Restore 'docs/budget.xlsx'` |
| See which files have been deleted | `chronocopy ls --deleted` |
| Bring deleted files back | `chronocopy restore --deleted --to ~/Restore 'docs/old'` |
| Restore absolutely everything | `chronocopy restore --date latest --to ~/Restore` |
| See which Macs have backups | `chronocopy repo hosts` |
| Restore another Mac's files | `chronocopy restore --host old-mac --date latest --to ~/Restore` |

For example, this is how you find a file that you deleted from your Mac and bring back its folder:

![A terminal running chronocopy ls --deleted, which lists three deleted files that are still kept on the NAS, followed by chronocopy restore --deleted for the folder docs/slides](assets/demo-deleted.svg)

If you are not sure how much a restore is going to bring back, add `--dry-run` first and chronocopy
will show you the list of files and their total size without writing anything.

A **date** can be written in several ways. You can give a day such as `2026-12-20`, which means the
last backup made on that day, or a more precise moment such as `2026-12-20T15:05`. You can also use a
snapshot id taken from the output of `snapshots`, the word `latest`, or `~1`, which stands for the snapshot
just before the newest one.

### Large files

To keep your NAS from filling up too quickly, files over 100 MB are stored as **a single current copy
without any history**. This means that when you restore an earlier date, you receive the newest copy of
such a file, and chronocopy tells you so in its output. You are free to change this limit, and you can
also set a different one for each file type:

```toml
[large_files]
default_limit = "500MB"
[large_files.by_extension]
mov = "50MB"
dmg = "0"    # never keep history
```

## Free space

Deleting a file on your Mac never removes it from the NAS the next time you run `backup`. Only the three
commands described here are able to delete anything, and all of them can show you their plan before
they act.

The **`cleanup`** command removes history that is older than your retention period:

```bash
chronocopy cleanup --dry-run
chronocopy cleanup
```

You can use an option such as `--keep-days 60` to override the `retention.keep_days` setting for one
run. Every date inside the retention period remains fully restorable, and the newest snapshot is never
removed. A file that you have deleted is kept for the whole period as well, counted from the backup
that first noticed that it was gone.

To stay quick, `cleanup`, `compress` and `purge` look only at the files that the history they remove has
named. A backup or one of these three that was interrupted can leave a file on the NAS that no snapshot
names. It does
no harm and only takes up space. To find and remove such files, run:

```bash
chronocopy cleanup --sweep
```

This lists every stored file, which can take many minutes over the network, so you need it only now and
then. The scheduled maintenance does not do it.

The **`compress`** command keeps the hourly detail for recent days only. It reduces every older day to
its last snapshot:

```bash
chronocopy compress --after-days 7 --dry-run
chronocopy compress --after-days 7
```

Today and the seven days before it keep all their snapshots. You can set `retention.compress_after_days`
instead of passing `--after-days`. What each older day looked like at its end stays restorable, but a
version that existed only during that day, because the file changed again before the last snapshot, is
deleted. The dry run lists the files that lose one. Afterwards `restore --date 2026-12-20` gives the same
result as before, while a time such as `2026-12-20T15:05` on a reduced day can give you the state of the
day before. The `~N` numbers of versions and snapshots change too. The scheduled backup runs `compress` only
if you [installed it with `--maintain`](#free-space-automatically).

The **`purge`** command is for the cases when you want particular files removed from the entire history
of this Mac right away, for example a pile of log files that should never have been backed up:

```bash
chronocopy purge 'dev/**/*.log' --dry-run
chronocopy purge 'dev/**/*.log'
```

It shows you the list of affected files and asks you to type `purge` before it goes ahead. Bear in mind
that if those files are still present in your folders, you also need to exclude them in the config
file, otherwise the next backup will simply copy them again.

## Connecting to the NAS

There are two ways to reach your NAS. The first is to mount the share yourself and point `repo` at it.
The second is to let chronocopy connect whenever it runs a command and disconnect again when it is
done. For the second approach, remove the `repo` line and add a section like this one:

```toml
[smb]
host = "nas.local"
share = "backup"
user = "me"
password = "your-password"
path = "chronocopy"   # folder inside the share
```

Please be aware that the password is stored in this file as plain text, so you should make sure that
nobody else on the machine can read it:

```bash
chmod 600 ~/.config/chronocopy/config.toml
```

You can then try out the connection with:

```bash
chronocopy config check --connect
```

If you have not run `repo init` yet, this command will report that there is no repository at that place,
which is perfectly fine at this stage because it already proves that the connection itself works.

chronocopy mounts the share below `~/.chronocopy/mnt`, so you will not see it appear in Finder. If the
share happens to be mounted already, chronocopy uses that existing mount and leaves it in place
afterwards, and with the `--no-mount` option it insists on finding an existing mount instead of creating
one.

You can also share one repository between several Macs, provided that each of them has its own `host`
name in its config file. `chronocopy repo hosts` lists them, and `snapshots`, `ls`, `versions`, `changes`
and `restore` read another Mac's backups with `--host`, which is how you get your files back on a new or
replacement Mac. A real path such as `~/.zshrc` is then still matched against the sources of the Mac you
are on.

## What is and is not backed up

For every regular file, chronocopy saves its content, name, modification time, permissions and extended
attributes, which means that your scripts are still executable after you restore them, and that Finder tags,
comments, custom icons and resource forks come back with their files. It also saves symbolic links, as links:
it records where each one points and never follows it. Empty folders and the extended attributes of folders
are kept too. Your include and exclude patterns,
and [`.gitignore` files](#skipping-what-git-ignores) where you ask for them, decide which files those
are. A file that you stop backing up in this way is not treated as deleted, and it stays in the older
snapshots.

There are, however, a few things that are **not** backed up, and you should know about them before you
rely on the tool:

- The owner and group of a file, the setuid, setgid and sticky bits, and the permissions of folders.
- Access control lists and file flags, such as "locked" or "hidden".
- The modification times of folders and of symbolic links.
- The attributes that macOS keeps for itself: `com.apple.provenance`, `com.apple.macl` and
  `com.apple.lastuseddate#PS`. The attributes of symbolic links and of a source folder itself are not kept
  either.
- Files whose names are not valid UTF-8, although you will receive a warning when chronocopy comes
  across one of these.

If a source folder is missing, cannot be read, or is suddenly empty, chronocopy **skips it with a
warning** and keeps its last backup as it was. It never interprets such a situation as if you had
deleted everything inside the folder.

To decide whether a file has changed, chronocopy compares its size and modification time with those of
the previous backup. Extended attributes are read at every backup, because adding a Finder tag changes
neither, and a change of them alone is recorded without copying the file again. An empty folder or a folder's
attributes come back with a restore of the snapshot that holds them, but not with `restore --version` or
`restore --deleted`. If you would prefer it to read every file again, use `backup --rehash`. It is also
a good idea to run `chronocopy check` from time to time, which reads the files stored on the NAS and
reports any damage, or `check --quick` if you only want to confirm that they are all there and have the
right size.

With `check --repair`, chronocopy also copies missing and damaged files to the NAS again, wherever a file on
this Mac still has exactly the content that was backed up. It deletes nothing, and each copy is read back
before it counts as repaired. Two things cannot be repaired this way, and they stay listed: older versions
that are no longer on this Mac, and large files of another Mac, for which you run `check --repair` on that
Mac. While it runs, no backup of this Mac and no cleanup, compress or purge can start.

## Scripts and AI agents

If you want to use chronocopy from a script, add the `--json` option to get a single machine-readable
document as the result, in the format described in [docs/json.md](docs/json.md). When there is no
terminal attached, chronocopy never stops to ask a question, so `cleanup`, `compress` and `purge` need the `--yes`
option in order to run. The exit code tells you how things went:

| Exit code | What it means |
| --- | --- |
| 0 | Everything succeeded. |
| 1 | Something went wrong and nothing was changed. |
| 2 | The command finished, but there were warnings. |
| 3 | `check` found data that is missing or damaged. |
| 4 | A confirmation was needed, but it was not given. |
| 5 | `--max-age` was given and the newest snapshot is older than that, or there is none. |

To watch that backups stay recent, run `chronocopy snapshots --max-age 26h` from your monitoring. It reads only
the manifests, so it is quick, and it exits with 5 when the newest snapshot is older than that. A backup that
finds nothing to change writes no snapshot, so choose a period longer than your longest stretch without changes.
It also shows how much the snapshots share: the dedup ratio is what all snapshots add up to, divided by what is
actually stored.

AI agents can get the reference by running `chronocopy llm-guide`, and the formats of the `--json`
documents with `chronocopy llm-guide --json-formats`. Both together are in the
[llms-full.txt](llms-full.txt) file, and there is a shorter index in [llms.txt](llms.txt).

## When something goes wrong

The table below lists the messages that you are most likely to run into, together with what you can do
about each of them.

| Message | What you can do about it |
| --- | --- |
| `no repository at …` | Either the share is not mounted, or you have not run `chronocopy repo init` yet. |
| `… in an older format` | The repository was made by a 1.x version. Create a new one in another folder with `chronocopy repo init`, point your config at it and back up again. |
| `… in a newer format` | Another Mac made the repository with a later version, so upgrade chronocopy on this one. |
| `share smb://… not reachable` | Check that your NAS is switched on and that the values in the `[smb]` section are correct. |
| `the repository is locked by …` | Another run is currently working with the repository. A lock left by a crashed run of this Mac is replaced automatically (with a warning). If it names another Mac or a process that is still running and that run has crashed, you can add `--break-lock`. |
| `others can read the password` | Restrict access to the config file with `chmod 600`. |
| `… is newer than the last snapshot` | A backup was interrupted before it could finish, so simply run `chronocopy backup` again. |
| `source … skipped` | The folder is missing or cannot be read. You may need to give your terminal access to it under System Settings → Privacy & Security. |
| `DAMAGED` or `MISSING` from `check` | The stored files in question are no longer good, and `backup` will not repair them on its own. Run `chronocopy check --repair`. What stays listed has no unchanged copy on this Mac; if the list names another Mac, run it there as well. |

For an explanation of every option that a command accepts, run `chronocopy help <command>`. You can
also read about all the commands in [docs/commands.md](docs/commands.md).

## Developing

If you would like to work on chronocopy itself, [DEVELOPMENT.md](DEVELOPMENT.md) will guide you
through it. The project is released under the MIT licence.
