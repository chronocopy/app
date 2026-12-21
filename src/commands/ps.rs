//! `ps`: what else is running, on this machine and on the repository.

use std::time::Instant;

use anyhow::Result;
use chrono::{DateTime, FixedOffset, TimeDelta, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{local_time, report, session::Link};
use crate::infra::{
    config::{Config, Location},
    interrupt::Interrupt,
    mount::Notify,
    processes,
    repo::{
        Repo,
        lock::{Holder, Operation},
    },
};

#[derive(Debug, Serialize, JsonSchema)]
pub struct LocalRun {
    pub pid: u32,
    pub started_at: DateTime<FixedOffset>,
    /// The program and its arguments.
    pub command: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RepositoryLock {
    pub operation: Operation,
    pub host: Option<String>,
    pub pid: Option<u32>,
    pub since: Option<DateTime<FixedOffset>>,
    /// A lock of this host whose process is gone.
    pub stale: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PsReport {
    /// The other chronocopy processes of this machine.
    pub local: Vec<LocalRun>,
    /// `null` if the repository could not be looked at.
    pub repository: Option<Vec<RepositoryLock>>,
    pub warnings: Vec<String>,
}

report!(PsReport => "chronocopy.ps/1");

struct Nas {
    link: Link,
    repo: Repo,
    host: String,
    holders: Vec<Holder>,
}

impl Nas {
    fn read(mut config: Config, no_mount: bool, interrupt: &Interrupt, notify: Notify) -> Result<Self> {
        // Asking should answer soon, also when the NAS is off.
        if let Location::Smb(smb) = &mut config.location {
            smb.retries = 0;
        }
        // An existing mount is used as it is: a running backup may depend on it, so it must stay.
        let link = Link::open(&config, true, interrupt, notify)
            .or_else(|_| Link::open(&config, no_mount, interrupt, notify))?;
        let repo = Repo::open(&link.root)?;
        let holders = repo.lock_holders()?;
        Ok(Self { link, repo, host: config.host.to_string(), holders })
    }
}

/// A config that did not load is a warning here: the local processes can be listed without one.
pub fn run(
    config: Result<Config>,
    no_mount: bool,
    interrupt: &Interrupt,
    notify: Notify,
    now: DateTime<Utc>,
) -> Result<PsReport> {
    let asked = Instant::now();
    let nas = config.and_then(|config| Nas::read(config, no_mount, interrupt, notify));
    interrupt.check()?;
    // Listed after the locks were read, so the process of every live lock is in it.
    let running = processes::others()?;
    let waited = asked.elapsed();

    let mut warnings = Vec::new();
    let repository = match nas {
        Ok(nas) => {
            // A lock that is gone by now belonged to a run that has just finished, so it is not stale.
            let remaining = nas.repo.lock_holders()?;
            let locks = nas
                .holders
                .into_iter()
                .map(|holder| {
                    let stale = holder.host.as_ref() == Some(&nas.host)
                        && holder.pid.is_some_and(|pid| running.iter().all(|process| process.pid != pid))
                        && remaining.contains(&holder);
                    let Holder { operation, host, pid, since } = holder;
                    RepositoryLock { operation, host, pid, since: since.map(local_time), stale }
                })
                .collect();
            warnings.extend(nas.link.close(notify));
            Some(locks)
        }
        Err(error) => {
            warnings.push(format!("the repository locks were not checked: {error:#}"));
            None
        }
    };
    let local = running
        .into_iter()
        .map(|process| {
            let age = TimeDelta::from_std(process.age.saturating_sub(waited)).unwrap_or_default();
            LocalRun { pid: process.pid, started_at: local_time(now - age), command: process.command }
        })
        .collect();
    Ok(PsReport { local, repository, warnings })
}
