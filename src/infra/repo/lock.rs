//! One writer per host, and nothing else running while stored files are deleted.

use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Repo;
use crate::{
    domain::{
        failure::{Code, Failure},
        types::HostName,
    },
    infra::processes,
};

const HOST_SUFFIX: &str = ".lock";
// A different suffix, so no host name can collide with it.
const MAINTENANCE: &str = "repository.maintenance";

#[derive(Debug, Serialize, Deserialize)]
struct Owner {
    host: String,
    pid: u32,
    started_at: DateTime<Utc>,
}

/// What a lock is held for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Backup,
    /// `cleanup`, `compress` or `purge`.
    Maintenance,
}

/// A lock as another run sees it. What cannot be read from the file is `None`.
#[derive(Debug, PartialEq, Eq)]
pub struct Holder {
    pub operation: Operation,
    pub host: Option<String>,
    pub pid: Option<u32>,
    pub since: Option<DateTime<Utc>>,
}

/// Removes its lock files when dropped.
#[derive(Debug, Default)]
pub struct Lock {
    paths: Vec<PathBuf>,
    /// Locks of crashed runs of this host that were replaced, as warnings.
    pub recovered: Vec<String>,
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.paths.iter().rev().for_each(|path| {
            let _ = fs::remove_file(path);
        });
    }
}

impl Lock {
    fn create(&mut self, path: PathBuf, host: &HostName, break_lock: bool) -> Result<()> {
        if break_lock {
            let _ = fs::remove_file(&path);
        }
        let owner = Owner { host: host.to_string(), pid: std::process::id(), started_at: Utc::now() };
        let open = || File::options().write(true).create_new(true).open(&path);
        let created = match open() {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => match abandoned(&path, host) {
                Some(note) => {
                    self.recovered.push(note);
                    open()
                }
                None => bail!(locked(&path)),
            },
            created => created,
        };
        let mut file = match created {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => bail!(locked(&path)),
            file => file.with_context(|| format!("cannot create lock {}", path.display()))?,
        };
        self.paths.push(path);
        file.write_all(&serde_json::to_vec(&owner)?)?;
        Ok(())
    }
}

/// Whether `owner` is a lock that a crashed run of this host left: the host is ours and no chronocopy
/// process of this Mac has its pid. A lock held by this very process is never abandoned.
fn stale(owner: &Owner, host: &HostName, own_pid: u32, running: &[u32]) -> bool {
    owner.host == host.as_str() && owner.pid != own_pid && !running.contains(&owner.pid)
}

/// Removes the lock at `path` if its run crashed, and says so. Anything unclear leaves the lock alone.
fn abandoned(path: &Path, host: &HostName) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let who = if bytes.is_empty() {
        // Created, but killed before it could say who holds it. A run that is still writing gets a second.
        thread::sleep(Duration::from_secs(1));
        if !fs::read(path).ok()?.is_empty() {
            return None;
        }
        "it was empty".to_string()
    } else {
        let found = owner(&bytes)?;
        let running: Vec<u32> = processes::others().ok()?.iter().map(|process| process.pid).collect();
        if !stale(&found, host, std::process::id(), &running) {
            return None;
        }
        format!("pid {}, since {}", found.pid, found.started_at.to_rfc3339())
    };
    // Still the lock that was judged, not a new one taken in the meantime.
    if fs::read(path).ok()? != bytes {
        return None;
    }
    fs::remove_file(path).ok()?;
    Some(format!("replaced the lock of a crashed run ({who})"))
}

fn owner(bytes: &[u8]) -> Option<Owner> {
    serde_json::from_slice(bytes).ok()
}

/// `None` if there is no lock at `path`.
fn holder(path: &Path, operation: Operation, host: Option<String>) -> Result<Option<Holder>> {
    let owner = match fs::read(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        bytes => owner(&bytes.with_context(|| format!("cannot read lock {}", path.display()))?),
    };
    Ok(Some(match owner {
        Some(o) => Holder { operation, host: Some(o.host), pid: Some(o.pid), since: Some(o.started_at) },
        None => Holder { operation, host, pid: None, since: None },
    }))
}

fn locked(path: &Path) -> Failure {
    let who = fs::read(path).ok().and_then(|bytes| owner(&bytes)).map_or_else(
        || "another run".into(),
        |o| format!("{} (pid {}, since {})", o.host, o.pid, o.started_at.to_rfc3339()),
    );
    Failure::new(
        Code::Locked,
        format!("the repository is locked by {who}"),
        "Wait for it to finish. If it crashed, run again with --break-lock.",
    )
}

impl Repo {
    fn locks(&self) -> PathBuf {
        self.root().join("locks")
    }

    fn host_lock(&self, host: &HostName) -> PathBuf {
        self.locks().join(format!("{host}{HOST_SUFFIX}"))
    }

    /// The lock file of every host that has one, with the host's name.
    fn host_locks(&self) -> Result<Vec<(PathBuf, String)>> {
        let mut locks = Vec::new();
        for entry in fs::read_dir(self.locks())? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // `._name` files are macOS metadata on SMB shares, not locks.
            if let Some(host) = name.strip_suffix(HOST_SUFFIX).filter(|_| !name.starts_with("._")) {
                locks.push((entry.path(), host.into()));
            }
        }
        Ok(locks)
    }

    /// Who holds a lock right now, without taking one. A maintenance run is listed once.
    pub fn lock_holders(&self) -> Result<Vec<Holder>> {
        let maintenance = holder(&self.locks().join(MAINTENANCE), Operation::Maintenance, None)?;
        let mut holders = Vec::new();
        for (path, host) in self.host_locks()? {
            let Some(found) = holder(&path, Operation::Backup, Some(host))? else { continue };
            // A maintenance run holds its host lock too.
            if !maintenance.as_ref().is_some_and(|m| m.host == found.host && m.pid == found.pid) {
                holders.push(found);
            }
        }
        holders.sort_by(|a, b| a.host.cmp(&b.host));
        holders.extend(maintenance);
        Ok(holders)
    }

    /// For `backup`. Takes its own lock before looking for the other one, so two cannot both pass.
    pub fn lock_for_backup(&self, host: &HostName, break_lock: bool) -> Result<Lock> {
        let mut lock = Lock::default();
        lock.create(self.host_lock(host), host, break_lock)?;
        let maintenance = self.locks().join(MAINTENANCE);
        if break_lock {
            let _ = fs::remove_file(&maintenance);
        }
        if maintenance.try_exists()? {
            // A maintenance run of this host that crashed leaves its lock behind.
            let note = abandoned(&maintenance, host).ok_or_else(|| locked(&maintenance))?;
            lock.recovered.push(note);
        }
        Ok(lock)
    }

    /// For `cleanup`, `compress` and `purge`, which delete files that all hosts share.
    pub fn lock_for_maintenance(&self, host: &HostName, break_lock: bool) -> Result<Lock> {
        let mut lock = Lock::default();
        lock.create(self.locks().join(MAINTENANCE), host, break_lock)?;
        lock.create(self.host_lock(host), host, break_lock)?;
        let ours = self.host_lock(host);
        for (path, _) in self.host_locks()?.into_iter().filter(|(path, _)| path != &ours) {
            if !break_lock {
                bail!(locked(&path));
            }
            fs::remove_file(&path).with_context(|| format!("cannot remove lock {}", path.display()))?;
        }
        Ok(lock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_and_maintenance_exclude_each_other() {
        let folder = tempfile::tempdir().unwrap();
        let repo = Repo::init(&folder.path().join("repo"), Utc::now()).unwrap();
        let (a, b) = (HostName::parse("a").unwrap(), HostName::parse("b").unwrap());

        let backup = repo.lock_for_backup(&a, false).unwrap();
        assert!(repo.lock_for_backup(&a, false).is_err());
        assert!(repo.lock_for_backup(&b, false).is_ok());
        assert!(repo.lock_for_maintenance(&b, false).is_err());
        // The failed attempt left nothing behind.
        drop(backup);
        let maintenance = repo.lock_for_maintenance(&b, false).unwrap();
        assert!(repo.lock_for_backup(&a, false).is_err());
        assert!(repo.lock_for_backup(&a, true).is_ok(), "a stale lock can be broken");
        drop(maintenance);
        assert!(repo.lock_for_backup(&a, false).is_ok());
        fs::write(repo.locks().join("._a.lock"), "macOS metadata").unwrap();
        assert!(repo.lock_for_maintenance(&b, false).is_ok());
    }

    #[test]
    fn only_a_dead_run_of_this_host_is_stale() {
        let owner = |host: &str, pid| Owner { host: host.into(), pid, started_at: Utc::now() };
        let host = HostName::parse("a").unwrap();
        assert!(stale(&owner("a", 10), &host, 1, &[2, 3]));
        assert!(!stale(&owner("a", 2), &host, 1, &[2, 3]), "its process is running");
        assert!(!stale(&owner("b", 10), &host, 1, &[]), "another host's pid says nothing here");
        assert!(!stale(&owner("a", 1), &host, 1, &[]), "held by this process");
    }

    #[test]
    fn holders_are_listed_once_each() {
        let folder = tempfile::tempdir().unwrap();
        let repo = Repo::init(&folder.path().join("repo"), Utc::now()).unwrap();
        let (a, b) = (HostName::parse("a").unwrap(), HostName::parse("b").unwrap());
        let listed = || {
            let holders = repo.lock_holders().unwrap();
            holders.into_iter().map(|h| (h.operation, h.host, h.pid)).collect::<Vec<_>>()
        };
        let held = |operation, host: &str, pid| (operation, Some(host.to_string()), pid);
        let us = Some(std::process::id());

        fs::write(repo.locks().join("._a.lock"), "macOS metadata").unwrap();
        assert_eq!(listed(), []);
        let backups = (repo.lock_for_backup(&b, false).unwrap(), repo.lock_for_backup(&a, false).unwrap());
        assert_eq!(listed(), [held(Operation::Backup, "a", us), held(Operation::Backup, "b", us)]);
        drop(backups);
        let maintenance = repo.lock_for_maintenance(&a, false).unwrap();
        assert_eq!(listed(), [held(Operation::Maintenance, "a", us)]);
        drop(maintenance);
        fs::write(repo.host_lock(&a), "").unwrap();
        assert_eq!(listed(), [held(Operation::Backup, "a", None)], "a lock that cannot be read still counts");
    }
}
