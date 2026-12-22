//! `schedule install`, `schedule uninstall`, `schedule status` and `schedule log`: run `backup` from a
//! launchd agent, and see what it did.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, FixedOffset, Local, TimeZone};
use schemars::JsonSchema;
use serde::Serialize;

use super::{maintain, report};
use crate::{
    domain::{
        failure::{Code, Failure},
        schedule::{self, Every, Hour, RunOutcome, Upkeep},
    },
    infra::{
        config::Config,
        launchd::{self, LogTail},
    },
};

#[derive(Debug)]
pub struct Options {
    pub config: PathBuf,
    pub no_mount: bool,
    pub every: Every,
    /// The hour from which the runs also do upkeep.
    pub maintain: Option<Hour>,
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
    /// What the runs do after the backup, deleting from the NAS without asking; empty without `--maintain`.
    pub maintain: Vec<Upkeep>,
    /// The local hour before which they do not; `null` without `--maintain`.
    pub maintain_hour: Option<Hour>,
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
    /// The local hour from which the runs also `compress` and `cleanup`; `null` if they never do.
    pub maintain_hour: Option<Hour>,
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

pub fn install(options: &Options, config: &Config) -> Result<ScheduleInstallReport> {
    let upkeep = options.maintain.map_or_else(Vec::new, |_| maintain::configured(config));
    if let Some(hour) = options.maintain {
        if upkeep.is_empty() {
            let hint =
                "Set retention.compress_after_days or retention.keep_days in the config, or leave out --maintain.";
            return Err(Failure::new(Code::Usage, "--maintain has nothing to do", hint).into());
        }
        let (every, last) = (options.every.hours(), options.every.last_hour());
        if hour.get() > last {
            let message = format!("with --every {every} the last run of a day is at {last:02}:00");
            let hint = format!("Pass --maintain {last} or an earlier hour, or run more often.");
            return Err(Failure::new(Code::Usage, message, hint).into());
        }
    }
    // Not resolved through symlinks, so that an upgrade behind a link is picked up.
    let program = std::env::current_exe().context("cannot tell where chronocopy is")?;
    let config_path = std::path::absolute(&options.config).context("invalid config path")?;
    let mut command = vec![text_of(&program)?, "--config".into(), text_of(&config_path)?];
    command.extend(options.no_mount.then(|| "--no-mount".into()));
    command.extend(["backup".into(), "--timestamp".into(), "--no-progress".into()]);
    let flag = |hour: Hour| [schedule::MAINTAIN.into(), hour.get().to_string()];
    command.extend(options.maintain.into_iter().flat_map(flag));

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
        maintain: upkeep,
        maintain_hour: options.maintain,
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
                        Run `chronocopy schedule install` again, with the same `--every`, `--no-mount` and `--maintain`.";

/// The agent file and launchd's view of it. If `launchctl` cannot be asked, the agent counts as not
/// loaded and a warning says why: this must not stop `status`.
pub fn scheduler() -> Result<(Scheduler, Option<String>)> {
    let paths = launchd::paths()?;
    let (loaded, warning) = match launchd::loaded() {
        Ok(loaded) => (loaded, None),
        Err(error) => (false, Some(format!("cannot tell whether the scheduled backup is loaded: {error:#}"))),
    };
    let warning = warning.or_else(|| launchd::program_replaced(&paths).then(|| REPLACED.into()));
    let maintain_hour = std::fs::read_to_string(&paths.plist).ok().and_then(|plist| schedule::maintenance_hour(&plist));
    let installed = paths.plist.exists();
    Ok((Scheduler { plist: text_of(&paths.plist)?, installed, loaded, maintain_hour }, warning))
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
