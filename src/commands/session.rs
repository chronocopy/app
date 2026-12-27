//! What every command that needs the repository starts with: connect, open, and finally disconnect.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::{Result, bail};

use super::progress::{Event, Progress};
use crate::{
    domain::{
        failure::{Code, Failure},
        manifest::Manifest,
        plan::{self, Inputs, Plan},
        types::HostName,
    },
    infra::{
        config::{Config, Location},
        interrupt::Interrupt,
        mount::{self, Connection, Notice, Notify},
        repo::Repo,
        scan::{self, Scan},
    },
};

/// Who is told what the connection does. Shared, because it is used again when the session closes.
pub type Notifier = Rc<dyn Fn(&Notice)>;

/// Tells nobody.
pub fn quiet() -> Notifier {
    Rc::new(|_| {})
}

/// Access to the folder that holds, or will hold, the repository.
#[derive(Debug)]
pub struct Link {
    pub root: PathBuf,
    connection: Option<Connection>,
}

impl Link {
    pub fn open(config: &Config, no_mount: bool, interrupt: &Interrupt, notify: Notify) -> Result<Self> {
        Ok(match &config.location {
            Location::Path(root) => Self { root: root.clone(), connection: None },
            Location::Smb(smb) => {
                let connection = mount::connect(smb, no_mount, interrupt, notify)?;
                let root = match &smb.path {
                    Some(path) => connection.path().join(path.as_str()),
                    None => connection.path().into(),
                };
                Self { root, connection: Some(connection) }
            }
        })
    }

    fn mount_point(&self) -> Option<&Path> {
        self.connection.as_ref().map(Connection::path)
    }

    /// Disconnects, and returns a warning if that did not work.
    pub fn close(self, notify: Notify) -> Option<String> {
        self.connection.and_then(|connection| connection.disconnect(notify))
    }
}

#[derive(Debug)]
pub struct Session {
    pub config: Config,
    pub repo: Repo,
    pub interrupt: Interrupt,
    pub progress: Progress,
    link: Link,
}

impl Session {
    pub fn open(config: Config, no_mount: bool, interrupt: Interrupt, notify: Notify) -> Result<Self> {
        let link = Link::open(&config, no_mount, &interrupt, notify)?;
        interrupt.check()?;
        let repo = Repo::open(&link.root)?;
        Ok(Self { config, repo, interrupt, progress: Progress::default(), link })
    }

    pub fn close(self, notify: Notify) -> Option<String> {
        self.progress.emit(Event::End);
        self.link.close(notify)
    }

    /// Reads the snapshots of another host from here on. A name that the repository does not have is
    /// refused, so that a typo does not look like a host without snapshots.
    pub fn switch_host(&mut self, host: HostName) -> Result<()> {
        let hosts = self.repo.hosts()?;
        if !hosts.contains(&host) {
            let names: Vec<_> = hosts.iter().map(HostName::as_str).collect();
            let there = match names.as_slice() {
                [] => "It has no backups yet.".into(),
                names => format!("It has: {}. See `chronocopy repo hosts`.", names.join(", ")),
            };
            bail!(Failure::new(Code::NotFound, format!("there is no host {host} in the repository"), there));
        }
        self.config.host = host;
        Ok(())
    }

    /// Scans the sources and compares them with the last backup.
    pub fn compare(&self, previous: Option<&Manifest>, rehash: bool) -> (Scan, Plan) {
        // A source such as `~` must not back up the mounted repository into itself.
        let avoid: Vec<_> = [Some(self.repo.root()), self.link.mount_point()].into_iter().flatten().collect();
        let sources = &self.config.sources;
        let scan = scan::scan(sources, previous, &avoid);
        let configured = sources.iter().map(|source| source.name.clone()).collect();
        let inputs = Inputs {
            previous,
            scanned: &scan.files,
            folders: &scan.folders,
            configured: &configured,
            large: &self.config.large,
            rehash,
        };
        let plan = plan::plan(inputs, |key| scan.absence(sources, key));
        (scan, plan)
    }
}
