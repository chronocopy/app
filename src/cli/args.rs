//! The command line. These doc comments are the help text and the command reference.

use std::{path::PathBuf, time::Duration};

use clap::{ArgAction, Args, Parser, Subcommand};
use clap_complete::Shell;

use crate::domain::{
    dates::DateSpec,
    duration,
    schedule::{Every, Hour},
    size,
    types::HostName,
};

const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (commit ",
    env!("CHRONOCOPY_COMMIT"),
    ", ",
    env!("CHRONOCOPY_COMMIT_DATE"),
    ", ",
    env!("CHRONOCOPY_TARGET"),
    ")"
);

// One wording per flag that several commands have, so that they cannot drift apart.
const DRY_RUN: &str = "Show what would happen and change nothing";
const BACKUP_DRY_RUN: &str = "Show what would happen and change nothing; same as `diff`";
const NO_PROGRESS: &str = "Do not show the percentage and each file on stderr while it runs";
const BREAK_LOCK: &str = "Clear a lock left by a crashed run; look at `chronocopy ps` first";
const BREAK_LOCKS: &str = "Clear locks left by crashed runs; look at `chronocopy ps` first";
const MAX_AGE: &str = "Exit with code 5 if the newest snapshot is older than this, such as 26h or 2d. A backup that \
finds nothing to change writes no snapshot, so use more than your longest stretch without changes";
const EXCLUDE: &str = "Leave these out, as <source>/<glob> or a real path";
const KEEP: &str = "Keep these, as <source>/<glob> or a real path";
const HOST: &str = "Read the snapshots of this host instead of your own; `repo hosts` lists them";
const RESTORE_EXAMPLES: &str = "\
Say which state to restore with --date, --version or --deleted.

Examples:
  chronocopy restore --date latest --to ~/Restore 'docs/reports'
  chronocopy restore --version '~1' --to ~/Restore ~/Documents/budget.xlsx

zsh reads an unquoted ~1 as a folder of its own, so keep the quotes around '~1'.";

/// Back up folders to a NAS share with dated snapshots, and restore any file as it was.
#[derive(Debug, Parser)]
#[command(name = "chronocopy", version = VERSION, disable_version_flag = true, disable_help_subcommand = true)]
pub struct Cli {
    /// Config file [default: ~/.config/chronocopy/config.toml]
    #[arg(long, global = true, value_name = "FILE")]
    pub config: Option<PathBuf>,

    /// Use an existing mount of the SMB share instead of connecting
    #[arg(long, global = true)]
    pub no_mount: bool,

    /// Print the result as one JSON document on stdout
    #[arg(long, global = true)]
    pub json: bool,

    /// Print version
    #[arg(short = 'v', long, action = ArgAction::Version, display_order = 1000)]
    version: Option<bool>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Copy new and changed files, and write a snapshot
    Backup {
        #[arg(long, help = BACKUP_DRY_RUN)]
        dry_run: bool,
        #[command(flatten)]
        options: BackupArgs,
        #[arg(long, help = BREAK_LOCK)]
        break_lock: bool,
        #[arg(long, help = NO_PROGRESS)]
        no_progress: bool,
        /// Print the start time on stderr first and show no progress, for log files
        #[arg(long)]
        timestamp: bool,
        /// Then run `compress` once a day and `cleanup` once a week, from this hour on (9 if none is given);
        /// both delete without asking
        #[arg(long, value_name = "HOUR", num_args = 0..=1, default_missing_value = Hour::DEFAULT)]
        #[arg(value_parser = str::parse::<Hour>, requires = "timestamp", conflicts_with = "dry_run")]
        maintain: Option<Hour>,
    },
    /// Show what the next backup would copy, without changing anything
    Diff(BackupArgs),
    /// Compare local sizes with what is on the NAS
    Status {
        #[arg(long, value_name = "DURATION", value_parser = duration::parse, help = MAX_AGE)]
        max_age: Option<Duration>,
    },
    /// Re-hash the stored files and report, or repair, missing or damaged ones
    Check {
        /// Only check that each file exists with the right size
        #[arg(long)]
        quick: bool,
        /// Copy missing and damaged files again from those on this Mac that still have the same content
        #[arg(long)]
        repair: bool,
        #[arg(long, requires = "repair", help = BREAK_LOCK)]
        break_lock: bool,
        #[arg(long, help = NO_PROGRESS)]
        no_progress: bool,
    },
    /// Delete history older than the retention period
    Cleanup {
        /// Days of history to keep [default: retention.keep_days]
        #[arg(long, value_name = "N")]
        keep_days: Option<u32>,
        #[arg(long, help = DRY_RUN)]
        dry_run: bool,
        /// Needed when there is no terminal; with one, cleanup does not ask
        #[arg(long)]
        yes: bool,
        /// Also remove files left by interrupted runs; lists the whole repository, which can take minutes
        #[arg(long)]
        sweep: bool,
        #[arg(long, help = BREAK_LOCKS)]
        break_lock: bool,
    },
    /// Keep only the last snapshot of each older day
    Compress {
        /// Days before today that keep every snapshot [default: retention.compress_after_days]
        #[arg(long, value_name = "N")]
        after_days: Option<u32>,
        #[arg(long, help = DRY_RUN)]
        dry_run: bool,
        /// Needed when there is no terminal; with one, compress does not ask
        #[arg(long)]
        yes: bool,
        #[arg(long, help = BREAK_LOCKS)]
        break_lock: bool,
    },
    /// Remove matching files from every snapshot of this host
    Purge {
        /// What to remove, as <source>/<glob> or a real path
        #[arg(required = true)]
        patterns: Vec<String>,
        #[arg(long, value_name = "PATTERN", help = KEEP)]
        exclude: Vec<String>,
        #[arg(long, help = DRY_RUN)]
        dry_run: bool,
        /// Do not ask for confirmation; needed when there is no terminal
        #[arg(long)]
        yes: bool,
        #[arg(long, help = BREAK_LOCKS)]
        break_lock: bool,
    },
    /// List the snapshots of this host
    Snapshots {
        #[command(flatten)]
        host: HostArgs,
        #[arg(long, value_name = "DURATION", value_parser = duration::parse, help = MAX_AGE)]
        max_age: Option<Duration>,
    },
    /// List files as they were at a date
    Ls {
        #[command(flatten)]
        host: HostArgs,
        #[command(flatten)]
        state: StateArgs,
        /// Add up the files by folder, N deep, instead of listing them; 0 shows only totals
        #[arg(long, value_name = "N")]
        level: Option<usize>,
        #[command(flatten)]
        files: FileArgs,
    },
    /// Show when matching files changed
    Versions {
        #[command(flatten)]
        host: HostArgs,
        /// Also show snapshots where nothing changed
        #[arg(long)]
        all: bool,
        /// Only from this date on
        #[arg(long, value_name = "DATE", value_parser = str::parse::<DateSpec>)]
        since: Option<DateSpec>,
        /// Files, as <source>/<glob> or a real path
        #[arg(required = true)]
        patterns: Vec<String>,
        #[arg(long, value_name = "PATTERN", help = EXCLUDE)]
        exclude: Vec<String>,
    },
    /// Show what changed between two snapshots; by default what the last backup did
    Changes {
        #[command(flatten)]
        host: HostArgs,
        /// Older snapshot: 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N, counted from the
        /// newest [default: the one before --to]
        #[arg(long, value_name = "DATE", value_parser = str::parse::<DateSpec>)]
        from: Option<DateSpec>,
        /// Newer snapshot, in the same forms [default: latest]
        #[arg(long, value_name = "DATE", value_parser = str::parse::<DateSpec>)]
        to: Option<DateSpec>,
        #[command(flatten)]
        files: FileArgs,
    },
    /// Copy files as they were into a folder; originals are never touched
    #[command(after_help = RESTORE_EXAMPLES)]
    Restore {
        #[command(flatten)]
        host: HostArgs,
        #[command(flatten)]
        state: StateArgs,
        /// Target folder
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
        /// Replace files that already exist in the target folder
        #[arg(long)]
        overwrite: bool,
        #[arg(long, help = DRY_RUN)]
        dry_run: bool,
        #[arg(long, help = NO_PROGRESS)]
        no_progress: bool,
        #[command(flatten)]
        files: FileArgs,
    },
    /// Show other chronocopy runs, on this Mac and on the NAS
    Ps,
    /// Browse, restore, back up and check in a full-screen window; needs a terminal
    Ui,
    /// Work with the repository
    #[command(subcommand)]
    Repo(RepoCommand),
    /// Run `backup` on a schedule with launchd
    #[command(subcommand)]
    Schedule(ScheduleCommand),
    /// Work with the config file
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Print the script that makes Tab complete commands and flags in a shell
    Completions {
        /// Shell to write the script for
        shell: Shell,
    },
    /// Print the reference for AI agents
    LlmGuide {
        /// Print the formats of the `--json` documents instead, which the reference leaves out
        #[arg(long)]
        json_formats: bool,
    },
    /// Print help for a command
    Help {
        /// Print the help of every command
        #[arg(long)]
        all: bool,
        command: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// Create the repository on the NAS
    Init,
    /// List the hosts that have backups in the repository
    Hosts,
    /// Measure how fast the NAS takes and gives back one large file and 1,000 small ones
    Speedtest {
        /// Size of the large file; the small ones add up to the same
        #[arg(long, value_name = "SIZE", default_value = "100MB", value_parser = size::parse)]
        size: u64,
        /// Rounds to run, 1 to 8
        #[arg(long, value_name = "N", default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..=8))]
        count: u32,
        #[arg(long, help = BREAK_LOCK)]
        break_lock: bool,
        #[arg(long, help = NO_PROGRESS)]
        no_progress: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ScheduleCommand {
    /// Write and load the launchd agent; installing again replaces it
    Install {
        /// Hours between runs: 1, 2, 3, 4, 6, 8, 12 or 24
        #[arg(long, value_name = "N", default_value = "1", value_parser = str::parse::<Every>)]
        every: Every,
        /// Also run `compress` once a day and `cleanup` once a week, from this hour on (9 if none is given);
        /// both delete without asking
        #[arg(long, value_name = "HOUR", num_args = 0..=1, default_missing_value = Hour::DEFAULT)]
        #[arg(value_parser = str::parse::<Hour>)]
        maintain: Option<Hour>,
        #[arg(long, help = DRY_RUN)]
        dry_run: bool,
    },
    /// Unload and remove the launchd agent
    Uninstall,
    /// Show whether the launchd agent is installed and loaded
    Status,
    /// Show the output of the scheduled runs, the newest 5 by default
    Log {
        /// Show the newest N runs
        #[arg(short = 'n', long, value_name = "N", conflicts_with = "all")]
        runs: Option<usize>,
        /// Show every run
        #[arg(long)]
        all: bool,
        /// Only runs that ended in an error
        #[arg(long)]
        failed: bool,
        /// Keep printing new output until interrupted
        #[arg(long, conflicts_with_all = ["all", "failed"])]
        follow: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Write a starter config file to edit; never overwrites one
    Init,
    /// Print where the config file is
    Path,
    /// Open the config file in an editor, then check it
    Edit {
        /// Editor command [default: $VISUAL, $EDITOR, then nano, mcedit or vi]
        #[arg(long, value_name = "CMD")]
        editor: Option<String>,
    },
    /// Show the config file in Finder
    Reveal,
    /// Validate the config and print what it resolves to
    Check {
        /// Also connect to the NAS and check that the repository is writable
        #[arg(long)]
        connect: bool,
    },
    /// List the files the config selects, with their sizes, as the next backup would see them
    Evaluate {
        /// Add up the files by folder, N deep, instead of listing them; 0 shows only totals
        #[arg(long, value_name = "N")]
        level: Option<usize>,
    },
}

#[derive(Debug, Args)]
pub struct BackupArgs {
    /// Hash every file instead of trusting size and modification time
    #[arg(long)]
    pub rehash: bool,
    /// Fail if a source folder is missing or unreadable
    #[arg(long)]
    pub strict: bool,
}

/// Whose snapshots a command reads. Never on a command that writes or deletes.
#[derive(Debug, Args)]
pub struct HostArgs {
    #[arg(long, value_name = "NAME", value_parser = str::parse::<HostName>, help = HOST)]
    pub host: Option<HostName>,
}

/// Which state of the files a command looks at.
#[derive(Debug, Args)]
pub struct StateArgs {
    /// Snapshot: 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N
    #[arg(long, value_parser = str::parse::<DateSpec>, conflicts_with = "version")]
    pub date: Option<DateSpec>,
    /// Version of each file instead of a snapshot: ~0 is the newest; quote it, as in '~1'
    #[arg(long, value_name = "~N", value_parser = versions_back)]
    pub version: Option<usize>,
    /// The last version of kept deleted files instead
    #[arg(long, conflicts_with = "version")]
    pub deleted: bool,
}

#[derive(Debug, Args)]
pub struct FileArgs {
    /// Files, as <source>/<glob> or a real path; a folder means everything below it
    pub patterns: Vec<String>,
    #[arg(long, value_name = "PATTERN", help = EXCLUDE)]
    pub exclude: Vec<String>,
}

fn versions_back(text: &str) -> Result<usize, String> {
    text.strip_prefix('~').unwrap_or(text).parse().map_err(|_| "expected ~N, such as ~1".into())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn definition_is_consistent() {
        Cli::command().debug_assert();
    }

    /// Every command that has one of these flags words it the same way.
    #[test]
    fn shared_flags_read_the_same_everywhere() {
        fn visit(command: &clap::Command, found: &mut Vec<(String, String)>) {
            for argument in command.get_arguments() {
                let help = argument.get_help().map(ToString::to_string).unwrap_or_default();
                found.push((argument.get_id().to_string(), help));
            }
            command.get_subcommands().for_each(|sub| visit(sub, found));
        }
        let mut found = Vec::new();
        visit(&Cli::command(), &mut found);
        let allowed = |id: &str| -> &[&str] {
            match id {
                "dry_run" => &[DRY_RUN, BACKUP_DRY_RUN],
                "no_progress" => &[NO_PROGRESS],
                "break_lock" => &[BREAK_LOCK, BREAK_LOCKS],
                "max_age" => &[MAX_AGE],
                "host" => &[HOST],
                _ => &[],
            }
        };
        let mut seen = 0;
        for (id, help) in &found {
            if !allowed(id).is_empty() {
                seen += 1;
                assert!(allowed(id).contains(&help.as_str()), "--{id}: {help}");
            }
        }
        assert!(seen >= 10, "found only {seen} shared flags");
    }
}
