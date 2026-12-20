//! `schedule install`, `schedule uninstall` and `schedule status`: run `backup` from a launchd agent.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use schemars::JsonSchema;
use serde::Serialize;

use super::report;
use crate::{
    domain::schedule::{self, Every},
    infra::launchd,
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

report!(
    ScheduleInstallReport => "chronocopy.schedule-install/1",
    ScheduleUninstallReport => "chronocopy.schedule-uninstall/1",
    ScheduleStatusReport => "chronocopy.schedule-status/1"
);

fn text(path: &Path) -> Result<String> {
    path.to_str().map(Into::into).with_context(|| format!("{} is not valid UTF-8", path.display()))
}

pub fn install(options: &Options) -> Result<ScheduleInstallReport> {
    // Not resolved through symlinks, so that an upgrade behind a link is picked up.
    let program = std::env::current_exe().context("cannot tell where chronocopy is")?;
    let config = std::path::absolute(&options.config).context("invalid config path")?;
    let mut command = vec![text(&program)?, "--config".into(), text(&config)?];
    command.extend(options.no_mount.then(|| "--no-mount".into()));
    command.extend(["backup".into(), "--timestamp".into()]);

    let paths = launchd::paths()?;
    let log = text(&paths.log)?;
    let agent = schedule::agent(&command, &log, options.every);
    if !options.dry_run {
        launchd::install(&paths, &agent)?;
    }
    Ok(ScheduleInstallReport {
        dry_run: options.dry_run,
        plist: text(&paths.plist)?,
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
    Ok(ScheduleUninstallReport { plist: text(&paths.plist)?, removed, warnings: vec![] })
}

/// The agent file and launchd's view of it. If `launchctl` cannot be asked, the agent counts as not
/// loaded and a warning says why: this must not stop `status`.
pub fn scheduler() -> Result<(Scheduler, Option<String>)> {
    let paths = launchd::paths()?;
    let (loaded, warning) = match launchd::loaded() {
        Ok(loaded) => (loaded, None),
        Err(error) => (false, Some(format!("cannot tell whether the scheduled backup is loaded: {error:#}"))),
    };
    Ok((Scheduler { plist: text(&paths.plist)?, installed: paths.plist.exists(), loaded }, warning))
}

pub fn status() -> Result<ScheduleStatusReport> {
    let (scheduler, warning) = scheduler()?;
    Ok(ScheduleStatusReport { scheduler, warnings: warning.into_iter().collect() })
}
