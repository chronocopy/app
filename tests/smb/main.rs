//! chronocopy against a real Samba server: the repository, locks and recovery over SMB, not over a folder.
//!
//! Linux only, and only with `--ignored`: they need Docker, passwordless `sudo` and `cifs-utils`, and the
//! CI job `smb` provides all three. A missing one fails the test, so the job cannot go green by skipping.
//! The `[smb]` mount itself is NetFS and macOS only, which these tests cannot reach: the repository is
//! mounted with `mount -t cifs` and configured as `repo`.
#![cfg(target_os = "linux")]

#[path = "../support/mod.rs"]
mod support;

mod running;
mod samba;

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use running::Running;
use samba::{Mount, Samba, Storage};
use support::{Env, Run, noise, tree};

/// Every file keeps its history, so everything lands in `objects/`.
const OBJECTS: &str = "[large_files]\ndefault_limit = \"1GB\"\n";
const SMALL_FILES: usize = 150;

/// A share, its mount and a config that backs up to it. Fields drop in this order, which is the safe one.
struct World {
    env: Env,
    mount: Option<Mount>,
    samba: Samba,
}

impl World {
    fn new(storage: Storage) -> Self {
        let samba = Samba::start(storage);
        let mount = samba.mount("a");
        let env = Env::on(&mount.path().join("repo"));
        env.configure(OBJECTS);
        Self { env, mount: Some(mount), samba }
    }

    /// The repository as the server holds it.
    fn server(&self) -> PathBuf {
        self.samba.data().join("repo")
    }

    fn on_server(&self, folder: &str) -> usize {
        files_below(&self.server().join(folder))
    }

    /// Mounts again at the same place, after the server has been brought back by `revive`.
    fn remount(&mut self, revive: impl FnOnce(&Samba)) {
        self.mount = None;
        revive(&self.samba);
        self.mount = Some(self.samba.mount("a"));
    }
}

fn files_below(path: &Path) -> usize {
    let Ok(entries) = fs::read_dir(path) else { return 0 };
    entries.map(|entry| entry.unwrap().path()).map(|path| if path.is_dir() { files_below(&path) } else { 1 }).sum()
}

/// Many small files and a big one that sorts last, so that a run has a long middle to be stopped in.
fn many_files(env: &Env) {
    for n in 0..SMALL_FILES {
        env.write_bytes(&format!("docs/f{n:03}.bin"), &noise(n as u64, 256 * 1024));
    }
    env.write_bytes("docs/zz-big.bin", &noise(9999, 128 * 1024 * 1024));
}

/// Every stored object holds exactly the bytes its name says: nothing half-written is under a real name.
fn objects_are_whole(objects: &Path) -> usize {
    let mut count = 0;
    for entry in walkdir::WalkDir::new(objects).min_depth(1).into_iter().map(Result::unwrap) {
        if entry.file_type().is_file() {
            let hash = blake3::hash(&fs::read(entry.path()).unwrap()).to_hex().to_string();
            assert_eq!(entry.file_name().to_str(), Some(hash.as_str()), "{} is damaged", entry.path().display());
            count += 1;
        }
    }
    count
}

fn content(files: BTreeMap<String, support::Meta>) -> BTreeMap<String, (String, u64)> {
    files.into_iter().map(|(path, (hash, _, size, _))| (path, (hash, size))).collect()
}

/// What a restore of the newest snapshot brings back is what the sources hold, byte for byte.
fn restores_the_sources(env: &Env, to: &str) {
    let run = env.run(&["restore", "--date", "latest", "--to", &env.to(to)]);
    assert!(matches!(run.code, 0 | 2), "{}{}", run.out, run.err);
    assert_eq!(content(tree(&env.path(to), &["docs", "dev"])), content(tree(&env.path(""), &["docs", "dev"])));
}

fn code(run: &Run) -> String {
    run.json()["code"].as_str().unwrap_or_default().to_string()
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn a_backup_restores_and_checks_clean_over_smb() {
    let world = World::new(Storage::Disk);
    let env = &world.env;
    env.configure("[large_files]\ndefault_limit = \"1MB\"\n");
    env.write("docs/a.txt", "one");
    env.write("docs/sub/b.txt", "two");
    env.write_bytes("dev/big.bin", &noise(1, 3 << 20));

    let first = env.run_json(&["backup"]).exits(0).json();
    let first_id = first["snapshot"].as_str().unwrap().to_string();
    // The size and time of every file came back from the server as they were written.
    let unchanged = env.run_json(&["backup"]).exits(0).json();
    assert!(unchanged["snapshot"].is_null(), "{unchanged}");

    env.write("docs/a.txt", "one, edited");
    env.remove("docs/sub/b.txt");
    env.write_bytes("dev/big.bin", &noise(2, 3 << 20));
    let second = env.run_json(&["backup"]).exits(0).json();
    assert!(second["snapshot"].is_string(), "{second}");
    // The current copy was replaced by a rename over the old one.
    assert_eq!(second["transfer"]["current_only"]["files"], 1, "{second}");
    assert_eq!(second["transfer"]["history"]["files"], 1, "{second}");
    env.run(&["check"]).exits(0);

    env.run(&["restore", "--date", &first_id, "--to", &env.to("old"), "docs/**"]).exits(0);
    assert_eq!(env.read("old/docs/a.txt"), "one");
    assert_eq!(env.read("old/docs/sub/b.txt"), "two");
    restores_the_sources(env, "new");
    assert_eq!(world.on_server("snapshots"), 2);
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn another_client_sees_the_lock_of_a_running_backup() {
    let world = World::new(Storage::Disk);
    let env = &world.env;
    many_files(env);
    // The same share through a second mount, as a second Mac would see it.
    let second = world.samba.mount("b");
    let config = env.read("config.toml").replace("mnt-a", "mnt-b");
    env.write("config-b.toml", &config);
    assert!(second.path().join("repo/repo.toml").exists());

    let mut running = Running::spawn(env, &["--json", "backup", "--progress"]);
    running.after_files(2);
    let refused = env.run_with(&env.path("config-b.toml"), &["--json", "backup"]).exits(1);
    assert_eq!(code(&refused), "locked", "{}{}", refused.out, refused.err);
    running.finish().exits(0);
    env.run(&["check"]).exits(0);
}

/// Names that differ only in case are two files locally. Samba ignores case by default, so on the share
/// they could be one: neither may ever replace the other.
#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn names_that_differ_only_in_case_do_not_overwrite_each_other() {
    let world = World::new(Storage::Disk);
    let env = &world.env;
    env.configure("[large_files]\ndefault_limit = \"1KB\"\n");
    env.write_bytes("dev/Report.bin", &noise(1, 4096));
    env.write_bytes("dev/report.bin", &noise(2, 4096));

    let backup = env.run(&["backup"]);
    assert!(matches!(backup.code, 0 | 2), "{}{}", backup.out, backup.err);
    env.run(&["check"]).exits(0);
    restores_the_sources(env, "out");
}

/// A backup whose server goes away in the middle: it stops with an error and no snapshot, nothing
/// half-written is under a real name, and once the server is back the next run finishes the job.
fn the_connection_drops(drop_it: impl FnOnce(&Samba), bring_back: impl FnOnce(&Samba)) {
    let mut world = World::new(Storage::Disk);
    many_files(&world.env);

    let mut running = Running::spawn(&world.env, &["--json", "backup", "--progress"]);
    running.after_files(2);
    drop_it(&world.samba);
    let failed = running.finish();
    assert_eq!(failed.code, 1, "{}{}", failed.out, failed.err);
    assert_eq!(code(&failed), "repository", "{}{}", failed.out, failed.err);

    // What reached the server, looked at on the server itself.
    let stored = objects_are_whole(&world.server().join("objects"));
    assert!(
        (1..=SMALL_FILES).contains(&stored),
        "{stored} objects: the run was not stopped in the middle\n{}",
        failed.err
    );
    for folder in ["snapshots", "inventory"] {
        assert_eq!(world.on_server(folder), 0, "{folder}");
    }

    world.remount(bring_back);
    // A lock that the run could not remove is the lock of a crashed run, and is replaced.
    let again = world.env.run(&["backup"]);
    assert!(matches!(again.code, 0 | 2), "{}{}", again.out, again.err);
    world.env.run(&["check"]).exits(0);
    world.env.run(&["cleanup", "--keep-days", "1", "--yes"]).exits(0);
    assert_eq!(world.on_server("tmp"), 0, "cleanup removes what the failed run left in tmp/");
    restores_the_sources(&world.env, "out");
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn a_server_that_goes_away_mid_backup_leaves_no_snapshot() {
    the_connection_drops(Samba::kill, Samba::restart);
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn a_server_that_stops_answering_mid_backup_leaves_no_snapshot() {
    the_connection_drops(Samba::pause, Samba::unpause);
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn a_share_that_fills_up_stops_the_backup_cleanly() {
    const SIZE: u32 = 24 * 1024;
    let world = World::new(Storage::Limited(SIZE));
    let env = &world.env;
    for n in 0..40u64 {
        env.write_bytes(&format!("docs/f{n:02}.bin"), &noise(n, 1 << 20));
    }

    let failed = env.run_json(&["backup"]).exits(1);
    assert_eq!(code(&failed), "repository", "{}{}", failed.out, failed.err);
    let hint = failed.json()["hint"].as_str().unwrap_or_default().to_string();
    assert!(hint.contains("free space"), "{hint}");
    let stored = objects_are_whole(&world.server().join("objects"));
    assert!((1..40).contains(&stored), "{stored} objects: the share did not fill up in the middle of the run");
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(world.on_server(folder), 0, "{folder}");
    }
    // Free space is read through the mount, so it shows how little there is.
    let free = env.run_json(&["status"]).json()["nas"]["free_bytes"].as_u64().unwrap();
    assert!(free < u64::from(SIZE) * 1024, "{free}");

    world.samba.grow(4 * SIZE);
    env.run(&["backup"]).exits(0);
    env.run(&["check"]).exits(0);
    restores_the_sources(env, "out");
}

/// The share has room for every file and the lock, but not for the snapshot that names them.
#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn a_share_with_no_room_for_the_snapshot_keeps_the_files_and_writes_none() {
    const PAGE: u64 = 4096;
    let world = World::new(Storage::Limited(8 * 1024));
    let env = &world.env;
    for n in 0..3u64 {
        env.write_bytes(&format!("docs/f{n}.bin"), &noise(n, 1 << 20));
    }
    // Everything but the three files and the lock file is used up.
    let df = Command::new("df").args(["-B1", "--output=avail"]).arg(world.samba.data()).output().unwrap();
    let free: u64 = String::from_utf8_lossy(&df.stdout).lines().last().unwrap().trim().parse().unwrap();
    let filler = world.samba.data().join("filler");
    let mut file = fs::File::create(&filler).unwrap();
    let mut left = free - (3 << 20) - PAGE;
    while left > 0 {
        let chunk = left.min(1 << 20);
        file.write_all(&vec![0; chunk as usize]).unwrap();
        left -= chunk;
    }
    file.sync_all().unwrap();

    env.run_json(&["backup"]).exits(1);
    assert_eq!(objects_are_whole(&world.server().join("objects")), 3);
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(world.on_server(folder), 0, "{folder}");
    }

    fs::remove_file(&filler).unwrap();
    let again = env.run_json(&["backup"]).exits(0).json();
    assert!(again["snapshot"].is_string(), "{again}");
    // The files that were stored the first time are found again, not copied again.
    assert_eq!(again["transfer"]["history"]["files"], 0, "{again}");
    env.run(&["check"]).exits(0);
    restores_the_sources(env, "out");
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn ctrl_c_mid_backup_stops_cleanly_and_the_next_run_finishes() {
    let world = World::new(Storage::Disk);
    let env = &world.env;
    many_files(env);

    let mut running = Running::spawn(env, &["--json", "backup", "--progress"]);
    running.after_files(2);
    running.signal("INT", 1);
    let stopped = running.finish();
    assert_eq!(stopped.code, 1, "{}{}", stopped.out, stopped.err);
    assert_eq!(code(&stopped), "interrupted", "{}{}", stopped.out, stopped.err);

    let stored = objects_are_whole(&world.server().join("objects"));
    assert!((2..=SMALL_FILES).contains(&stored), "{stored} objects: the run was not stopped in the middle");
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(world.on_server(folder), 0, "{folder}");
    }

    env.run(&["backup"]).exits(0);
    env.run(&["check"]).exits(0);
    restores_the_sources(env, "out");
}

/// A run that dies without cleaning up: its lock stays on the share, and the next run replaces it.
fn the_run_dies(how: impl FnOnce(&Running)) {
    let world = World::new(Storage::Disk);
    let env = &world.env;
    many_files(env);

    let mut running = Running::spawn(env, &["--json", "backup", "--progress"]);
    // Every small file is done, so the big one is being copied.
    running.after_files(SMALL_FILES);
    how(&running);
    let _ = running.finish();

    assert_eq!(world.on_server("snapshots"), 0);
    assert_eq!(world.on_server("locks"), 1, "the dead run's lock is still there");
    objects_are_whole(&world.server().join("objects"));
    let ps = env.run_json(&["ps"]).json();
    let locks = ps["repository"].as_array().unwrap();
    assert!(locks.iter().any(|lock| lock["stale"] == true), "{ps}");

    let again = env.run(&["backup"]).exits(2);
    assert!(again.err.contains("replaced the lock of a crashed run"), "{}", again.err);
    env.run(&["check"]).exits(0);
    env.run(&["cleanup", "--keep-days", "1", "--yes"]).exits(0);
    assert_eq!(world.on_server("tmp"), 0);
    restores_the_sources(env, "out");
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn a_second_ctrl_c_leaves_a_lock_that_the_next_run_replaces() {
    the_run_dies(|running| running.signal("INT", 2));
}

#[test]
#[ignore = "needs Docker, passwordless sudo and cifs-utils: run with --ignored"]
fn a_killed_backup_leaves_a_lock_that_the_next_run_replaces() {
    the_run_dies(|running| running.signal("KILL", 1));
}
