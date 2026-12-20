//! This user's launchd agent: where its files are, and `launchctl`.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

use super::{config::home, sys};
use crate::domain::{
    failure::{Code, Failure},
    schedule::LABEL,
};

/// A running backup gets this long to stop; launchd kills it after 20 seconds.
const UNLOAD_PATIENCE: Duration = Duration::from_secs(30);

pub struct Paths {
    pub plist: PathBuf,
    pub log: PathBuf,
}

pub fn paths() -> Result<Paths> {
    let library = home()?.join("Library");
    Ok(Paths { plist: library.join(format!("LaunchAgents/{LABEL}.plist")), log: library.join("Logs/chronocopy.log") })
}

/// Writes the agent and loads it, replacing one that is already there.
pub fn install(paths: &Paths, plist: &str) -> Result<()> {
    require_macos()?;
    for file in [&paths.plist, &paths.log] {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).with_context(|| format!("cannot create {}", folder.display()))?;
        }
    }
    unload()?;
    fs::write(&paths.plist, plist).with_context(|| format!("cannot write {}", paths.plist.display()))?;
    // An agent that was disabled by hand would refuse to load.
    succeed(&["enable", &service()])?;
    succeed(&["bootstrap", &domain(), path_text(&paths.plist)?])
}

/// Unloads and removes the agent; `false` if there was none.
pub fn uninstall(paths: &Paths) -> Result<bool> {
    require_macos()?;
    let loaded = unload()?;
    match fs::remove_file(&paths.plist) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(loaded),
        Err(error) => Err(error).with_context(|| format!("cannot remove {}", paths.plist.display())),
    }
}

fn require_macos() -> Result<()> {
    ensure!(
        cfg!(target_os = "macos"),
        Failure::new(Code::Error, "scheduling needs launchd, which only macOS has", "Use cron or a systemd timer.")
    );
    Ok(())
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str().with_context(|| format!("{} is not valid UTF-8", path.display()))
}

fn domain() -> String {
    format!("gui/{}", sys::user_id())
}

fn service() -> String {
    format!("{}/{LABEL}", domain())
}

fn launchctl(arguments: &[&str]) -> Result<Output> {
    Command::new("/bin/launchctl").args(arguments).output().context("cannot run launchctl")
}

fn succeed(arguments: &[&str]) -> Result<()> {
    let output = launchctl(arguments)?;
    if !output.status.success() {
        let why = String::from_utf8_lossy(&output.stderr);
        bail!("launchctl {} failed: {}", arguments.join(" "), why.trim());
    }
    Ok(())
}

fn loaded() -> Result<bool> {
    Ok(launchctl(&["print", &service()])?.status.success())
}

/// `bootout` returns before the agent is gone, and loading it again would then fail.
fn unload() -> Result<bool> {
    if !loaded()? {
        return Ok(false);
    }
    let output = launchctl(&["bootout", &service()])?;
    let started = Instant::now();
    while loaded()? {
        if started.elapsed() >= UNLOAD_PATIENCE {
            let why = String::from_utf8_lossy(&output.stderr);
            bail!("the scheduled backup could not be unloaded: {}", why.trim());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Ok(true)
}
