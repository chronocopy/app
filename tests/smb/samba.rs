//! A real Samba server in a container, and cifs mounts of it.
//!
//! Needs Docker, passwordless `sudo` and `cifs-utils`. When one is missing the test fails with the
//! command's own message, so a broken CI job can never pass by testing nothing.

use std::{
    fs,
    net::TcpListener,
    path::{Path, PathBuf},
    process::{self, Command},
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

use tempfile::TempDir;

/// Pinned by digest, like the actions in the workflows.
const IMAGE: &str = "dockurr/samba@sha256:2a0452a12b7a244a22f18d0f233101bb8d4952b5500ae263905e3b9dad3bf2ae";
const SHARE: &str = "Backup";
const USER: &str = "tester";
const PASSWORD: &str = "test-password";
const BOOT: Duration = Duration::from_secs(60);

pub enum Storage {
    /// Whatever disk the runner has.
    Disk,
    /// A tmpfs of this many KiB, which makes a full share a real `ENOSPC`.
    Limited(u32),
}

/// Runs a command that has to succeed, and returns what it printed.
fn succeed(command: &mut Command) -> String {
    let output = command.output().unwrap_or_else(|error| panic!("cannot run {command:?}: {error}"));
    assert!(
        output.status.success(),
        "{command:?} failed ({}):\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn sudo(arguments: &[&str]) -> String {
    succeed(Command::new("sudo").arg("-n").args(arguments))
}

fn docker(arguments: &[&str]) -> String {
    succeed(Command::new("docker").args(arguments))
}

fn id(flag: &str) -> String {
    succeed(Command::new("id").arg(flag))
}

pub struct Samba {
    name: String,
    port: u16,
    folder: TempDir,
    data: PathBuf,
    limited: bool,
}

impl Samba {
    pub fn start(storage: Storage) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        fs::create_dir(&data).unwrap();
        // Bound and released again just to learn a free port, so it stays the same across restarts.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let name = format!("chronocopy-smb-{}-{}", process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        // Built before anything is started, so `Drop` cleans up whatever got as far as existing.
        let samba = Self { name, port, folder, data, limited: matches!(storage, Storage::Limited(_)) };
        let (uid, gid) = (id("-u"), id("-g"));

        if let Storage::Limited(kib) = storage {
            let options = format!("size={kib}k,uid={uid},gid={gid},mode=0755");
            sudo(&["mount", "-t", "tmpfs", "-o", &options, "tmpfs", &samba.data.display().to_string()]);
        }
        docker(&[
            "run",
            "-d",
            "--name",
            &samba.name,
            "-p",
            &format!("127.0.0.1:{port}:445"),
            "-e",
            &format!("NAME={SHARE}"),
            "-e",
            &format!("USER={USER}"),
            "-e",
            &format!("PASS={PASSWORD}"),
            "-e",
            &format!("UID={uid}"),
            "-e",
            &format!("GID={gid}"),
            "-v",
            &format!("{}:/shared", samba.data.display()),
            IMAGE,
        ]);
        samba
    }

    /// What the server really holds, whatever state the client side is in.
    pub fn data(&self) -> &Path {
        &self.data
    }

    /// Mounts the share at a folder of its own. The same `name` gives the same folder again, so a path
    /// stays valid across a remount. Soft, with a short echo interval, so that a dead server makes
    /// operations fail within seconds instead of hanging for good.
    pub fn mount(&self, name: &str) -> Mount {
        let dir = self.folder.path().join(format!("mnt-{name}"));
        fs::create_dir_all(&dir).unwrap();
        let options = format!(
            "port={},username={USER},password={PASSWORD},vers=3.0,uid={},gid={},file_mode=0644,dir_mode=0755,soft,echo_interval=5",
            self.port,
            id("-u"),
            id("-g")
        );
        let started = Instant::now();
        loop {
            let mut command = Command::new("sudo");
            command.args(["-n", "mount", "-t", "cifs", &format!("//127.0.0.1/{SHARE}"), &dir.display().to_string()]);
            let output = command.args(["-o", &options]).output().unwrap();
            if output.status.success() {
                return Mount { dir };
            }
            assert!(
                started.elapsed() < BOOT,
                "cannot mount the share: {}\nserver log:\n{}",
                String::from_utf8_lossy(&output.stderr),
                succeed(Command::new("docker").args(["logs", "--tail", "30", &self.name]))
            );
            thread::sleep(Duration::from_millis(500));
        }
    }

    /// The server goes away at once, and connections to it are reset.
    pub fn kill(&self) {
        docker(&["kill", &self.name]);
    }

    pub fn restart(&self) {
        docker(&["start", &self.name]);
    }

    /// The server stops answering without closing anything, as when a cable is pulled.
    pub fn pause(&self) {
        docker(&["pause", &self.name]);
    }

    pub fn unpause(&self) {
        docker(&["unpause", &self.name]);
    }

    /// Makes a `Storage::Limited` share bigger.
    pub fn grow(&self, kib: u32) {
        assert!(self.limited, "only a limited share can grow");
        sudo(&["mount", "-o", &format!("remount,size={kib}k"), &self.data.display().to_string()]);
    }
}

impl Drop for Samba {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", &self.name]).output();
        if self.limited {
            let _ = Command::new("sudo").args(["-n", "umount", "-l"]).arg(&self.data).output();
        }
    }
}

pub struct Mount {
    dir: PathBuf,
}

impl Mount {
    pub fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        // Lazy, because a mount of a dead server cannot be unmounted any other way.
        let _ = Command::new("sudo").args(["-n", "umount", "-f", "-l"]).arg(&self.dir).output();
    }
}
