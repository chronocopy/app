//! This user's launchd agent: where its files are, and `launchctl`.

use std::{
    fs,
    io::{ErrorKind, Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};

use super::{config::home, sys};
use crate::domain::{
    failure::{Code, Failure},
    schedule::{self, LABEL},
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

/// The file the scheduled runs write to: the one the agent file names, or else the default, so that the
/// log of an agent that was uninstalled or made by an older version is still found.
pub fn log_path(paths: &Paths) -> PathBuf {
    fs::read_to_string(&paths.plist)
        .ok()
        .and_then(|plist| schedule::log_path(&plist))
        .map_or_else(|| paths.log.clone(), PathBuf::from)
}

/// Whether the program of the agent changed after the agent file was written, by an upgrade say. launchd
/// then still expects the old signature, and may kill the next run before it writes anything.
pub fn program_replaced(paths: &Paths) -> bool {
    let replaced = || {
        let program = schedule::program(&fs::read_to_string(&paths.plist).ok()?)?;
        let (program, agent) = (fs::metadata(program).ok()?, fs::metadata(&paths.plist).ok()?);
        // The change time, because an unpacked release keeps the modification time of its build.
        Some((program.ctime(), program.ctime_nsec()) > (agent.mtime(), agent.mtime_nsec()))
    };
    replaced().unwrap_or(false)
}

/// The text of the log; `None` if nothing has been written yet.
pub fn read_log(path: &Path) -> Result<Option<String>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

/// What is appended to the log from a point on, for `schedule log --follow`.
pub struct LogTail {
    path: PathBuf,
    offset: u64,
}

impl LogTail {
    /// Starts at the end of the file as it is now.
    pub fn at_end(path: &Path) -> Self {
        Self { path: path.into(), offset: fs::metadata(path).map_or(0, |meta| meta.len()) }
    }

    /// The text written since the last call. A file that became shorter was replaced, so it is read from
    /// the start; one that is not there yet gives nothing.
    pub fn appended(&mut self) -> Result<String> {
        let Ok(mut file) = fs::File::open(&self.path) else { return Ok(String::new()) };
        let length = file.metadata().context("cannot read the log")?.len();
        if length < self.offset {
            self.offset = 0;
        }
        file.seek(SeekFrom::Start(self.offset)).context("cannot read the log")?;
        let mut bytes = vec![];
        file.read_to_end(&mut bytes).with_context(|| format!("cannot read {}", self.path.display()))?;
        self.offset += bytes.len() as u64;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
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

/// A warning if macOS would ask for the NAS and protected folders again on every scheduled run: it only
/// remembers those permissions for a program with a real code signature.
pub fn signature_warning(program: &Path) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let output = Command::new("/usr/bin/codesign").arg("-dvv").arg(program).output().ok()?;
    if !forgotten(&String::from_utf8_lossy(&output.stderr)) {
        return None;
    }
    let program = program.display();
    Some(format!(
        "{program} has no code signature that macOS can remember, so every scheduled run will ask again for access to the NAS and to folders like Documents and Desktop. \
         Sign it with `codesign --force --sign - --identifier com.chronocopy.cli {program}` and run `chronocopy schedule install` again with the same options, or give it Full Disk Access in System Settings."
    ))
}

/// Whether `codesign -dvv` reports a program that is unsigned or only signed by the linker.
fn forgotten(report: &str) -> bool {
    report.contains("not signed at all") || report.contains("linker-signed")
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

/// Whether launchd has the agent loaded; never, off macOS.
pub fn loaded() -> Result<bool> {
    Ok(cfg!(target_os = "macos") && launchctl(&["print", &service()])?.status.success())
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

#[cfg(test)]
mod tests {
    use std::{fs, io::Write};

    use super::{LogTail, forgotten};

    #[test]
    fn the_tail_returns_only_what_was_appended() {
        let dir = std::env::temp_dir().join(format!("chronocopy-tail-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("log");
        let mut tail = LogTail::at_end(&path);
        assert_eq!(tail.appended().unwrap(), "");
        fs::write(&path, "one\n").unwrap();
        assert_eq!(tail.appended().unwrap(), "one\n");
        fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"two\n").unwrap();
        assert_eq!(tail.appended().unwrap(), "two\n");
        assert_eq!(tail.appended().unwrap(), "");
        fs::write(&path, "3\n").unwrap();
        assert_eq!(tail.appended().unwrap(), "3\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_real_signature_is_remembered() {
        assert!(forgotten("/bin/x: code object is not signed at all"));
        assert!(forgotten("CodeDirectory v=20400 flags=0x20002(adhoc,linker-signed) hashes=921+0"));
        assert!(!forgotten("CodeDirectory v=20400 flags=0x2(adhoc) hashes=231+2\nIdentifier=com.chronocopy.cli"));
        assert!(!forgotten("Authority=Developer ID Application: Someone"));
    }
}
