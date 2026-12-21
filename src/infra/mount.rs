//! Connecting to the SMB share for the length of one command, and disconnecting again.

use std::{
    fs::File,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::Result;

use super::{config::Smb, interrupt::Interrupt};

/// How the share was reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// Mounted by this run, at the given attempt.
    Mounted(u32),
    /// Found mounted already, by Finder, by hand or by another run.
    Existing,
}

/// Why the share was not unmounted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// `--no-mount` never unmounts.
    NoMount,
    /// Mounted by someone else, not at our own mount point.
    NotOurs,
    /// Another run is still using it, and unmounts it when it is the last.
    InUse,
}

/// What the connection is doing, for whoever wants to show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Connecting(String),
    Retry { attempt: u32, error: String, pause: Duration },
    Connected { point: PathBuf, took: Duration, how: How },
    Disconnecting,
    Disconnected { took: Duration },
    Kept { point: PathBuf, why: Why },
}

pub type Notify<'a> = &'a dyn Fn(&Notice);

/// A mounted share. Unmounts on drop, but only our own mount point and only as the last run using it.
#[derive(Debug)]
pub struct Connection {
    point: PathBuf,
    owned: bool,
    /// Started with `--no-mount`.
    no_mount: bool,
    /// Holds a shared lock for as long as this run is connected.
    in_use: File,
}

impl Connection {
    pub fn path(&self) -> &Path {
        &self.point
    }

    /// Unmounts and returns a warning if the share could not be released.
    pub fn disconnect(mut self, notify: Notify) -> Option<String> {
        self.release(notify)
    }

    fn release(&mut self, notify: Notify) -> Option<String> {
        let why = if !std::mem::take(&mut self.owned) {
            Some(if self.no_mount { Why::NoMount } else { Why::NotOurs })
        } else if !alone(&self.in_use) {
            Some(Why::InUse)
        } else {
            None
        };
        if let Some(why) = why {
            notify(&Notice::Kept { point: self.point.clone(), why });
            return None;
        }
        notify(&Notice::Disconnecting);
        let started = Instant::now();
        let warning = system::unmount(&self.point);
        if warning.is_none() {
            notify(&Notice::Disconnected { took: started.elapsed() });
        }
        warning
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // Errors are reported by `disconnect`; this only covers a panic.
        let _ = self.release(&|_| {});
    }
}

/// Makes this run's shared lock exclusive, which fails while another run holds one too.
fn alone(in_use: &File) -> bool {
    // Changing the kind of a held lock is unspecified, so it is given up first.
    in_use.unlock().is_ok() && in_use.try_lock().is_ok()
}

/// `use_existing` is `--no-mount`: require a mount that is already there and leave it alone.
pub fn connect(smb: &Smb, use_existing: bool, interrupt: &Interrupt, notify: Notify) -> Result<Connection> {
    system::connect(smb, use_existing, interrupt, notify)
}

#[cfg(target_os = "macos")]
mod system {
    use std::{
        fs::{self, File},
        io::{self, ErrorKind},
        net::{TcpStream, ToSocketAddrs},
        os::unix::fs::DirBuilderExt,
        path::{Path, PathBuf},
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    use anyhow::{Context, Result, bail};

    use super::{Connection, How, Notice, Notify};
    use crate::{
        domain::failure::{Code, Failure},
        infra::{
            config::{self, Smb},
            interrupt::Interrupt,
            sys::netfs,
        },
    };

    const PAUSES: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10)];
    const UNMOUNT_PATIENCE: Duration = Duration::from_secs(10);

    pub fn connect(smb: &Smb, use_existing: bool, interrupt: &Interrupt, notify: Notify) -> Result<Connection> {
        // Per share, not per mount point: a run may use the mount point of another config.
        let folder = config::home()?.join(".chronocopy/run");
        // Taken before looking at the mounts, so a run that is unmounting finishes first.
        let in_use = join(&folder.join(format!("{}.lock", smb.address.share.to_lowercase())))?;
        let (point, owned) = find_or_mount(smb, use_existing, interrupt, notify)?;
        Ok(Connection { point, owned, no_mount: use_existing, in_use })
    }

    /// Marks this run as a user of the share until the file is closed, also by the process dying.
    pub fn join(lock: &Path) -> Result<File> {
        let open = || {
            if let Some(folder) = lock.parent() {
                fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
            }
            let file = File::options().write(true).create(true).truncate(false).open(lock)?;
            file.lock_shared()?;
            io::Result::Ok(file)
        };
        open().with_context(|| format!("cannot lock {}", lock.display()))
    }

    /// The mount point, and whether this run may unmount it.
    fn find_or_mount(smb: &Smb, use_existing: bool, interrupt: &Interrupt, notify: Notify) -> Result<(PathBuf, bool)> {
        let started = Instant::now();
        let connected =
            |point: &Path, how| notify(&Notice::Connected { point: point.into(), took: started.elapsed(), how });
        if let Some(found) = existing(smb, use_existing)? {
            connected(&found.0, How::Existing);
            return Ok(found);
        }
        if use_existing {
            bail!(Failure::new(
                Code::Unreachable,
                format!("share {} is not mounted", smb.address),
                "Mount it first, or run without --no-mount.",
            ));
        }

        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&smb.mount_point)
            .with_context(|| format!("cannot create mount point {}", smb.mount_point.display()))?;

        notify(&Notice::Connecting(smb.address.to_string()));
        let mut pauses = PAUSES.into_iter();
        let mut tries = 0;
        loop {
            interrupt.check()?;
            tries += 1;
            let error = match attempt_mount(smb) {
                Ok(()) => {
                    let point = resolved(&smb.mount_point);
                    connected(&point, How::Mounted(tries));
                    return Ok((point, true));
                }
                Err(error) => error,
            };
            // An attempt that timed out may still have succeeded in the meantime.
            if let Some(found) = existing(smb, use_existing)? {
                connected(&found.0, How::Mounted(tries));
                return Ok(found);
            }
            // Retrying a refused password could lock the account.
            let refused = matches!(error.raw_os_error(), Some(libc::EAUTH | libc::EACCES | libc::EPERM))
                || error.kind() == ErrorKind::NotFound;
            if refused || tries > smb.retries {
                bail!(unreachable(smb, &error, tries));
            }
            let pause = pauses.next().unwrap_or(PAUSES[2]);
            notify(&Notice::Retry { attempt: tries, error: error.to_string(), pause });
            thread::sleep(pause);
        }
    }

    fn resolved(path: &Path) -> PathBuf {
        fs::canonicalize(path).unwrap_or_else(|_| path.into())
    }

    /// The share if it is mounted already, preferring our own mount point.
    fn existing(smb: &Smb, use_existing: bool) -> Result<Option<(PathBuf, bool)>> {
        let ours = resolved(&smb.mount_point);
        let mounts = netfs::smb_mounts().context("cannot list mounted file systems")?;
        let mut matching = mounts.iter().filter(|mount| smb.address.matches(&mount.from)).peekable();
        let first = matching.peek().copied();
        // A mount at our own mount point, left by a crashed run or in use by another one, is ours to
        // release if we turn out to be the last.
        let found = matching.find(|mount| mount.on == ours).or(first);
        Ok(found.map(|mount| (mount.on.clone(), !use_existing && mount.on == ours)))
    }

    fn attempt_mount(smb: &Smb) -> io::Result<()> {
        probe(smb)?;
        // NetFS has no timeout of its own, so it runs on a thread that we can give up on.
        let (sender, receiver) = mpsc::channel();
        let (url, point) = (smb.address.url(), smb.mount_point.clone());
        let (user, password) = (smb.address.user.clone(), smb.password.clone());
        thread::spawn(move || sender.send(netfs::mount(&url, &point, &user, password.reveal())));
        receiver.recv_timeout(smb.connect_timeout).unwrap_or_else(|_| Err(ErrorKind::TimedOut.into()))
    }

    /// A plain TCP connection tells "the NAS is off" apart from a mount problem, within the timeout.
    fn probe(smb: &Smb) -> io::Result<()> {
        let mut last = io::Error::from(ErrorKind::NotConnected);
        for address in smb.address.server().to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, smb.connect_timeout) {
                Ok(_) => return Ok(()),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn unreachable(smb: &Smb, error: &io::Error, tries: u32) -> Failure {
        let hint = match error.raw_os_error() {
            Some(libc::EAUTH | libc::EACCES | libc::EPERM) => "Check `user` and `password` in the [smb] section.",
            Some(libc::ENOENT) => "Check that `share` names a share that exists on the server.",
            _ => "Check that the NAS is on, or run with --no-mount if it is already mounted.",
        };
        Failure::new(
            Code::Unreachable,
            format!(
                "share {} not reachable after {tries} tries (timeout {}s): {error}",
                smb.address,
                smb.connect_timeout.as_secs_f32()
            ),
            hint,
        )
    }

    pub fn unmount(point: &Path) -> Option<String> {
        let started = Instant::now();
        loop {
            let error = netfs::unmount(point).err()?;
            if error.raw_os_error() != Some(libc::EBUSY) || started.elapsed() >= UNMOUNT_PATIENCE {
                let point = point.display();
                return Some(format!("the share is still mounted at {point} ({error}); run `umount {point}` later"));
            }
            thread::sleep(Duration::from_millis(500));
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod system {
    use std::path::Path;

    use anyhow::{Result, bail};

    use super::{Connection, Notify};
    use crate::{
        domain::failure::{Code, Failure},
        infra::{config::Smb, interrupt::Interrupt},
    };

    pub fn connect(_: &Smb, _: bool, _: &Interrupt, _: Notify) -> Result<Connection> {
        bail!(Failure::new(Code::Config, "[smb] is only supported on macOS", "Mount the share and set `repo` instead."))
    }

    pub fn unmount(_: &Path) -> Option<String> {
        None
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn only_the_last_run_unmounts_the_share() {
        let folder = tempfile::tempdir().unwrap();
        let lock = folder.path().join("run/share.lock");
        let run = |owned, no_mount| Connection {
            point: folder.path().into(),
            owned,
            no_mount,
            in_use: system::join(&lock).unwrap(),
        };
        let notices = RefCell::new(Vec::new());
        let notify = |notice: &Notice| notices.borrow_mut().push(notice.clone());
        let kept = |why| Notice::Kept { point: folder.path().into(), why };

        let (backup, status) = (run(true, false), run(true, false));
        assert_eq!(status.disconnect(&notify), None, "left to the backup");
        assert_eq!(notices.take(), [kept(Why::InUse)]);
        // Unmounting a folder that is not a mount fails, which shows that it was tried.
        assert!(backup.disconnect(&notify).is_some(), "the last run unmounts");
        assert_eq!(notices.take(), [Notice::Disconnecting], "no `Disconnected` for a share that stayed");
        // A `--no-mount` run keeps the share in place too, and never unmounts it.
        let (status, no_mount) = (run(true, false), run(false, true));
        assert_eq!(status.disconnect(&notify), None, "left to the run with --no-mount");
        assert_eq!(no_mount.disconnect(&notify), None);
        assert_eq!(notices.take(), [kept(Why::InUse), kept(Why::NoMount)]);
        assert_eq!(run(false, false).disconnect(&notify), None, "a mount that is not ours");
        assert_eq!(notices.take(), [kept(Why::NotOurs)]);
        assert!(run(true, false).disconnect(&notify).is_some());
    }
}
