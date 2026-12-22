//! `schedule install`, `schedule uninstall`, `schedule status` and `schedule log`: run `backup` from a
//! launchd agent, and see what it did.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, Local, TimeZone};
use schemars::JsonSchema;
use serde::Serialize;

use super::report;
use crate::{
    domain::schedule::{self, Every, RunOutcome},
    infra::launchd::{self, LogTail},
};

#[derive(Debug)]
pub struct Options {
    pub config: PathBuf,
    pub no_mount: bool,
    pub every: Every,
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScheduleInstallReport {
    pub dry_run: bool,
    /// The agent file.
    pub plist: String,
    /// What the agent runs, the program first.
    pub command: Vec<String>,
    /// Where the output of the runs goes.
    pub log: String,
    pub every_hours: u8,
    /// The content of the agent file.
    pub agent: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScheduleUninstallReport {
    /// The agent file.
    pub plist: String,
    /// `false` if nothing was scheduled.
    pub removed: bool,
    pub warnings: Vec<String>,
}

/// What launchd and the disk say about the agent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Scheduler {
    /// The agent file.
    pub plist: String,
    /// The agent file exists.
    pub installed: bool,
    /// launchd has the agent loaded, so it will run.
    pub loaded: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScheduleStatusReport {
    #[serde(flatten)]
    pub scheduler: Scheduler,
    pub warnings: Vec<String>,
}

/// What `schedule log` shows.
#[derive(Debug)]
pub struct LogOptions {
    /// The newest this many runs; all of them if `None`.
    pub count: Option<usize>,
    /// Only runs that ended in an error.
    pub failed: bool,
}

/// One scheduled run, as the log has it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LogRun {
    /// When the run started, in local time; `null` for output that has no start line.
    pub started: Option<DateTime<FixedOffset>>,
    pub outcome: RunOutcome,
    /// Everything the run wrote, without the start line.
    pub output: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ScheduleLogReport {
    /// The file that was read.
    pub log: String,
    /// The file exists; if not, no scheduled run has written anything yet.
    pub exists: bool,
    /// All runs in the file, before `--failed` and `-n`.
    pub total_runs: usize,
    /// The runs shown, oldest first.
    pub runs: Vec<LogRun>,
    pub warnings: Vec<String>,
}

report!(
    ScheduleInstallReport => "chronocopy.schedule-install/1",
    ScheduleUninstallReport => "chronocopy.schedule-uninstall/1",
    ScheduleStatusReport => "chronocopy.schedule-status/1",
    ScheduleLogReport => "chronocopy.schedule-log/1"
);

fn text_of(path: &Path) -> Result<String> {
    path.to_str().map(Into::into).with_context(|| format!("{} is not valid UTF-8", path.display()))
}

pub fn install(options: &Options) -> Result<ScheduleInstallReport> {
    // Not resolved through symlinks, so that an upgrade behind a link is picked up.
    let program = std::env::current_exe().context("cannot tell where chronocopy is")?;
    let config = std::path::absolute(&options.config).context("invalid config path")?;
    let mut command = vec![text_of(&program)?, "--config".into(), text_of(&config)?];
    command.extend(options.no_mount.then(|| "--no-mount".into()));
    command.extend(["backup".into(), "--timestamp".into(), "--no-progress".into()]);

    let paths = launchd::paths()?;
    let log = text_of(&paths.log)?;
    let agent = schedule::agent(&command, &log, options.every);
    if !options.dry_run {
        launchd::install(&paths, &agent)?;
    }
    Ok(ScheduleInstallReport {
        dry_run: options.dry_run,
        plist: text_of(&paths.plist)?,
        command,
        log,
        every_hours: options.every.hours(),
        agent,
        warnings: launchd::signature_warning(&program).into_iter().collect(),
    })
}

pub fn uninstall() -> Result<ScheduleUninstallReport> {
    let paths = launchd::paths()?;
    let removed = launchd::uninstall(&paths)?;
    Ok(ScheduleUninstallReport { plist: text_of(&paths.plist)?, removed, warnings: vec![] })
}

const REPLACED: &str = "chronocopy was replaced after the schedule was installed, so macOS may stop the next run. \
                        Run `chronocopy schedule install` again, with the same `--every` and `--no-mount`.";

/// The agent file and launchd's view of it. If `launchctl` cannot be asked, the agent counts as not
/// loaded and a warning says why: this must not stop `status`.
pub fn scheduler() -> Result<(Scheduler, Option<String>)> {
    let paths = launchd::paths()?;
    let (loaded, warning) = match launchd::loaded() {
        Ok(loaded) => (loaded, None),
        Err(error) => (false, Some(format!("cannot tell whether the scheduled backup is loaded: {error:#}"))),
    };
    let warning = warning.or_else(|| launchd::program_replaced(&paths).then(|| REPLACED.into()));
    Ok((Scheduler { plist: text_of(&paths.plist)?, installed: paths.plist.exists(), loaded }, warning))
}

pub fn status() -> Result<ScheduleStatusReport> {
    let (scheduler, warning) = scheduler()?;
    Ok(ScheduleStatusReport { scheduler, warnings: warning.into_iter().collect() })
}

/// The log of the scheduled runs, from where the agent says it writes.
pub fn log_file() -> Result<PathBuf> {
    Ok(launchd::log_path(&launchd::paths()?))
}

/// Starts watching the log for what is appended from now on.
pub fn tail() -> Result<LogTail> {
    Ok(LogTail::at_end(&log_file()?))
}

pub fn log(options: &LogOptions) -> Result<ScheduleLogReport> {
    let path = log_file()?;
    let text = launchd::read_log(&path)?;
    let all = text.as_deref().map(schedule::runs).unwrap_or_default();
    let total_runs = all.len();
    let mut shown: Vec<_> =
        all.into_iter().filter(|run| !options.failed || run.outcome == RunOutcome::Failed).collect();
    shown.drain(..shown.len().saturating_sub(options.count.unwrap_or(usize::MAX)));
    let runs = shown
        .into_iter()
        .map(|run| LogRun {
            started: run
                .started
                .and_then(|time| Local.from_local_datetime(&time).earliest())
                .map(|time| time.fixed_offset()),
            outcome: run.outcome,
            output: run.output,
        })
        .collect();
    Ok(ScheduleLogReport { log: text_of(&path)?, exists: text.is_some(), total_runs, runs, warnings: vec![] })
}
