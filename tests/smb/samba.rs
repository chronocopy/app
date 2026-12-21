//! A real Samba server in a container, and cifs mounts of it.
//!
//! Needs Docker, passwordless `sudo` and `cifs-utils`. When one is missing the test fails with the
//! command's own message, so a broken CI job can never pass by testing nothing.

use std::{
    fs,
    io::Write,
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{self, Command, Stdio},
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
    /// A folder of the runner, which the tests can read while the server is down.
    Disk,
    /// A tmpfs of this many KiB inside the container, which makes a full share a real `ENOSPC`. It
    /// belongs to the container, so what it holds is read with `data`, which copies it out.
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
    copies: AtomicU32,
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
        let limited = matches!(storage, Storage::Limited(_));
        let samba = Self { name, port, folder, data, limited, copies: AtomicU32::new(0) };
        // The image refuses root. A root test run, as in a container on a Mac, gets a plain user for Samba, and
        // the shared folder is open to everyone so that this user can write to it.
        let plain = |id: String| if id == "0" { "1000".to_string() } else { id };
        let (uid, gid) = (plain(id("-u")), plain(id("-g")));
        fs::set_permissions(&samba.data, fs::Permissions::from_mode(0o777)).unwrap();

        let share = match storage {
            Storage::Disk => format!("{}:/shared", samba.data.display()),
            Storage::Limited(kib) => format!("type=tmpfs,destination=/shared,tmpfs-size={}", u64::from(kib) * 1024),
        };
        let flag = if limited { "--mount" } else { "-v" };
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
            flag,
            &share,
            IMAGE,
        ]);
        if limited {
            // Whoever Samba runs as has to be able to write to the share.
            docker(&["exec", &samba.name, "chmod", "0777", "/shared"]);
        }
        samba
    }

    /// What the server really holds, whatever state the client side is in. For `Storage::Limited` it is a
    /// copy made now, which is also possible while the server is paused or stopped.
    pub fn data(&self) -> PathBuf {
        if !self.limited {
            return self.data.clone();
        }
        let copy = self.folder.path().join(format!("copy-{}", self.copies.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&copy).unwrap();
        // `docker cp` skips tmpfs mounts, so the repository is streamed out as a tar archive.
        let archive = Command::new("docker")
            .args(["exec", &self.name, "tar", "-C", "/shared", "-cf", "-", "repo"])
            .output()
            .unwrap();
        assert!(archive.status.success(), "tar in the container failed: {}", String::from_utf8_lossy(&archive.stderr));
        let mut extract =
            Command::new("tar").args(["-xf", "-", "-C"]).arg(&copy).stdin(Stdio::piped()).spawn().unwrap();
        extract.stdin.take().unwrap().write_all(&archive.stdout).unwrap();
        assert!(extract.wait().unwrap().success(), "cannot unpack the copy of the share");
        copy
    }

    /// Mounts the share at a folder of its own. The same `name` gives the same folder again, so a path
    /// stays valid across a remount. Soft, with a short echo interval, so that a dead server makes
    /// operations fail within seconds instead of hanging for good.
    pub fn mount(&self, name: &str) -> Mount {
        let dir = self.folder.path().join(format!("mnt-{name}"));
        fs::create_dir_all(&dir).unwrap();
        let options = format!(
            "port={},username={USER},password={PASSWORD},vers=3.0,uid={},gid={},file_mode=0644,dir_mode=0755,soft,echo_interval=1",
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

    fn exec(&self, script: &str) -> String {
        docker(&["exec", &self.name, "sh", "-c", script])
    }

    /// Free space on the share, in KiB, as the server sees it.
    pub fn free_kib(&self) -> u64 {
        let df = self.exec("df -k /shared | tail -n 1");
        df.split_whitespace().nth(3).and_then(|free| free.parse().ok()).unwrap_or_else(|| panic!("df said: {df}"))
    }

    /// Fills the share with one file until only `kib` are left free.
    pub fn leave_free(&self, kib: u64) {
        let free = self.free_kib();
        assert!(free > kib, "only {free} KiB are free, so {kib} cannot be left");
        self.exec(&format!("dd if=/dev/zero of=/shared/filler bs=1024 count={} 2>/dev/null", free - kib));
        assert_eq!(self.free_kib(), kib, "the filler did not leave the space that was asked for");
    }

    /// Removes the filler again.
    pub fn make_room(&self) {
        self.exec("rm -f /shared/filler");
    }
}

impl Drop for Samba {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", &self.name]).output();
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
