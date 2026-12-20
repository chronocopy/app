//! The command line. These doc comments are the help text and the command reference.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::domain::{dates::DateSpec, schedule::Every};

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

/// Back up folders to a NAS share with dated snapshots, and restore any file as it was.
#[derive(Debug, Parser)]
#[command(name = "chronocopy", version = VERSION, disable_help_subcommand = true)]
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

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Copy new and changed files, and write a snapshot
    Backup {
        /// Show what would happen; same as `diff`
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        options: BackupArgs,
        /// Clear a lock left by a crashed run
        #[arg(long)]
        break_lock: bool,
        /// Show the percentage and each file on stderr while it runs
        #[arg(long)]
        progress: bool,
        /// Print the start time on stderr first, for log files
        #[arg(long)]
        timestamp: bool,
    },
    /// Show what the next backup would copy, without changing anything
    Diff(BackupArgs),
    /// Compare local sizes with what is on the NAS
    Status,
    /// Re-hash the stored files and report missing or damaged ones
    Check {
        /// Only check that each file exists with the right size
        #[arg(long)]
        quick: bool,
        /// Show the percentage and each file on stderr while it runs
        #[arg(long)]
        progress: bool,
    },
    /// Delete history older than the retention period
    Cleanup {
        /// Days of history to keep [default: retention.keep_days]
        #[arg(long, value_name = "N")]
        keep_days: Option<u32>,
        /// List what would go and the space freed
        #[arg(long)]
        dry_run: bool,
        /// Do not require a terminal
        #[arg(long)]
        yes: bool,
        /// Clear locks left by crashed runs
        #[arg(long)]
        break_lock: bool,
    },
    /// Remove matching files from every snapshot of this host
    Purge {
        /// What to remove, as <source>/<glob>
        #[arg(required = true)]
        patterns: Vec<String>,
        /// Keep these, as <source>/<glob>
        #[arg(long, value_name = "PATTERN")]
        exclude: Vec<String>,
        /// Stop after the list
        #[arg(long)]
        dry_run: bool,
        /// Do not ask for confirmation
        #[arg(long)]
        yes: bool,
        /// Clear locks left by crashed runs
        #[arg(long)]
        break_lock: bool,
    },
    /// List the snapshots of this host
    List,
    /// List files as they were at a date
    Ls {
        /// Snapshot to show: 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N
        #[arg(long, value_parser = str::parse::<DateSpec>, conflicts_with = "version")]
        date: Option<DateSpec>,
        /// Show which version of each file `restore --version` would pick
        #[arg(long, value_name = "~N", value_parser = versions_back)]
        version: Option<usize>,
        /// List kept deleted files instead
        #[arg(long, conflicts_with = "version")]
        deleted: bool,
        #[command(flatten)]
        files: FileArgs,
    },
    /// Show when matching files changed
    Versions {
        /// Also show snapshots where nothing changed
        #[arg(long)]
        all: bool,
        /// Only from this date on
        #[arg(long, value_name = "DATE", value_parser = str::parse::<DateSpec>)]
        since: Option<DateSpec>,
        /// Files, as <source>/<glob>
        #[arg(required = true)]
        patterns: Vec<String>,
        /// Leave these out, as <source>/<glob>
        #[arg(long, value_name = "PATTERN")]
        exclude: Vec<String>,
    },
    /// Copy files as they were into a folder; originals are never touched
    Restore {
        /// Restore the state at: 2026-12-20, 2026-12-20T15:05, a snapshot id, latest or ~N
        #[arg(long, value_parser = str::parse::<DateSpec>, conflicts_with = "version")]
        date: Option<DateSpec>,
        /// Restore an earlier version of each file: ~0 is the newest
        #[arg(long, value_name = "~N", value_parser = versions_back)]
        version: Option<usize>,
        /// Restore the last version of kept deleted files
        #[arg(long, conflicts_with = "version")]
        deleted: bool,
        /// Target folder
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
        /// Replace files that already exist in the target folder
        #[arg(long)]
        overwrite: bool,
        /// List the files and total size only
        #[arg(long)]
        dry_run: bool,
        /// Show the percentage and each file on stderr while it runs
        #[arg(long)]
        progress: bool,
        #[command(flatten)]
        files: FileArgs,
    },
    /// Show other chronocopy runs, on this Mac and on the NAS
    Ps,
    /// Create the repository
    Init,
    /// Run `backup` on a schedule with launchd
    #[command(subcommand)]
    Schedule(ScheduleCommand),
    /// Work with the config file
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Print the whole reference, for AI agents
    LlmGuide,
    /// Print help for a command
    Help {
        /// Print the help of every command
        #[arg(long)]
        all: bool,
        command: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum ScheduleCommand {
    /// Write and load the launchd agent; installing again replaces it
    Install {
        /// Hours between runs: 1, 2, 3, 4, 6, 8, 12 or 24
        #[arg(long, value_name = "N", default_value = "1", value_parser = str::parse::<Every>)]
        every: Every,
        /// Show the agent file and change nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Unload and remove the launchd agent
    Uninstall,
    /// Show whether the launchd agent is installed and loaded
    Status,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Write a starter config file to edit; never overwrites one
    Init,
    /// Validate the config and print what it resolves to
    Check {
        /// Also connect to the NAS and check that the repository is writable
        #[arg(long)]
        connect: bool,
    },
    /// List the files the config selects, with their sizes, as the next backup would see them
    Evaluate,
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

#[derive(Debug, Args)]
pub struct FileArgs {
    /// Files, as <source>/<glob>; a folder means everything below it
    pub patterns: Vec<String>,
    /// Leave these out, as <source>/<glob>
    #[arg(long, value_name = "PATTERN")]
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
}
