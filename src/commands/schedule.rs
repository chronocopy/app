//! `schedule install` and `schedule uninstall`: run `backup` from a launchd agent.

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

report!(
    ScheduleInstallReport => "chronocopy.schedule-install/1",
    ScheduleUninstallReport => "chronocopy.schedule-uninstall/1"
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
        warnings: vec![],
    })
}

pub fn uninstall() -> Result<ScheduleUninstallReport> {
    let paths = launchd::paths()?;
    let removed = launchd::uninstall(&paths)?;
    Ok(ScheduleUninstallReport { plist: text(&paths.plist)?, removed, warnings: vec![] })
}
