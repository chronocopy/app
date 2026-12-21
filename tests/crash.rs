//! A backup that is killed at any moment never leaves a snapshot that looks complete but is not.

mod support;

use std::{fs, thread, time::Duration};

use chrono::Utc;
use chronocopy::{
    commands::{
        backup::{self, Options},
        progress::{Event, Progress},
    },
    domain::{
        failure::{Code, Failure},
        types::Jobs,
    },
};
use support::{Env, noise, tree};

const FOLDERS: &[&str] = &["docs", "dev"];
/// The big file is current-only: restoring an older date gives its newest copy, by design.
const LARGE: &str = "[large_files]\ndefault_limit = \"2MB\"\n";
const BIG: &str = "docs/big.bin";

/// State 1 writes everything; state 2 changes a third of the files, adds some and rewrites the big file.
fn populate(env: &Env, state: u64) {
    for n in 0..24u64 {
        let changed = state == 2 && n % 3 == 0;
        env.write_bytes(&format!("docs/f{n:02}.bin"), &noise(n + if changed { 1000 } else { 0 }, 256 * 1024));
    }
    for n in 0..8u64 {
        if state == 1 && n >= 4 {
            let _ = fs::remove_file(env.path(&format!("dev/src/m{n}.rs")));
            continue;
        }
        env.write_bytes(&format!("dev/src/m{n}.rs"), &noise(5000 + n, 40 * 1024));
    }
    env.write_bytes(BIG, &noise(9000 + state, 3 * 1024 * 1024));
}

type Content = std::collections::BTreeMap<String, (String, u64)>;

/// Hash and size only: the sources are rewritten every round, so their times differ from round to round.
fn content(files: std::collections::BTreeMap<String, support::Meta>) -> Content {
    files.into_iter().filter(|(path, _)| path != BIG).map(|(path, (hash, _, size, _))| (path, (hash, size))).collect()
}

fn sources(env: &Env) -> Content {
    content(tree(&env.path(""), FOLDERS))
}

fn restored(env: &Env, to: &str) -> Content {
    // A big file that an interrupted run replaced is reported with a warning, which is exit code 2.
    let run = env.run(&["restore", "--date", "latest", "--to", &env.to(to)]);
    assert!(matches!(run.code, 0 | 2), "{}{}", run.out, run.err);
    content(tree(&env.path(to), FOLDERS))
}

#[test]
fn a_killed_backup_leaves_the_last_snapshot_or_a_complete_new_one() {
    let env = Env::new();
    env.configure(LARGE);
    populate(&env, 1);
    let first = sources(&env);
    populate(&env, 2);
    let second = sources(&env);
    assert_ne!(first, second);

    // Early delays hit the start of the run, later ones its middle and its end.
    let delays = [0, 3, 6, 10, 15, 20, 30, 40, 60, 100, 160, 250, 400];
    let mut killed_running = 0;
    for (round, delay) in delays.into_iter().enumerate() {
        fs::remove_dir_all(env.repo()).unwrap();
        env.run(&["repo", "init"]).exits(0);
        populate(&env, 1);
        env.run(&["backup"]).exits(0);
        populate(&env, 2);

        let mut child = env.spawn(&["backup"]);
        thread::sleep(Duration::from_millis(delay));
        if child.try_wait().unwrap().is_none() {
            killed_running += 1;
        }
        let _ = child.kill();
        child.wait().unwrap();

        // Whatever the moment: nothing the repository names is missing or damaged (a newer current copy of
        // the big file is only a warning), and the newest snapshot is state 1 or state 2, never a mixture.
        let check = env.run(&["--json", "check"]);
        assert!(matches!(check.code, 0 | 2), "delay {delay}: {}{}", check.out, check.err);
        assert!(check.json()["unreadable"].as_array().unwrap().is_empty(), "delay {delay}: {}", check.out);
        let latest = restored(&env, &format!("killed{round}"));
        assert!(latest == first || latest == second, "delay {delay}: a mixture of both states was restored");

        // The next run needs no `--break-lock`, and finishes the job.
        let again = env.run(&["backup"]);
        assert!(matches!(again.code, 0 | 2), "delay {delay}: {}{}", again.out, again.err);
        env.run(&["check"]).exits(0);
        assert_eq!(restored(&env, &format!("done{round}")), second, "delay {delay}");
    }
    assert!(killed_running > 0, "no backup was still running when it was killed, so nothing was tested");
}

#[test]
fn an_inventory_behind_its_snapshot_is_reported_and_corrected() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    env.run(&["backup"]).exits(0);
    let inventory = env.repo().join("inventory/testmac.json.zst");
    let stale = fs::read(&inventory).unwrap();
    env.write("docs/b.txt", "b");
    env.run(&["backup"]).exits(0);
    env.run(&["check"]).exits(0);

    // Killed between writing the snapshot and the inventory.
    fs::write(&inventory, &stale).unwrap();
    let check = env.run(&["--json", "check"]).exits(2).json();
    assert!(check["warnings"][0].as_str().unwrap().contains("behind"), "{check}");
    env.run(&["backup"]).exits(0);
    env.run(&["check"]).exits(0);

    // Or before the inventory existed at all.
    fs::remove_file(&inventory).unwrap();
    env.run(&["check"]).exits(2);
    env.run(&["backup"]).exits(0);
    env.run(&["check"]).exits(0);
    assert_eq!(env.run(&["--json", "ls"]).json()["files"].as_array().unwrap().len(), 2);
}

#[test]
fn a_truncated_or_damaged_manifest_is_found_and_never_trusted() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    env.run(&["backup"]).exits(0);
    env.write("docs/b.txt", "b");
    env.run(&["backup"]).exits(0);
    let snapshot = fs::read_dir(env.repo().join("snapshots/testmac")).unwrap().next().unwrap().unwrap().path();
    let inventory = env.repo().join("inventory/testmac.json.zst");

    for path in [&snapshot, &inventory] {
        let good = fs::read(path).unwrap();
        let mut flipped = good.clone();
        let middle = flipped.len() / 2;
        flipped[middle] ^= 0x01;
        for bad in [good[..good.len() - 5].to_vec(), flipped] {
            fs::write(path, bad).unwrap();
            for arguments in [&["check", "--quick"][..], &["check"]] {
                let check = env.run(&[&["--json"], arguments].concat()).exits(3).json();
                assert_eq!(check["unreadable"].as_array().unwrap().len(), 1, "{check}");
            }
            if path == &inventory {
                // What the last backup knew cannot be read, so nothing is guessed.
                env.write("docs/c.txt", "c");
                env.run(&["backup"]).exits(1);
                assert_eq!(env.count("snapshots"), 2);
                env.remove("docs/c.txt");
            }
        }
        fs::write(path, good).unwrap();
        env.run(&["check"]).exits(0);
    }
}

#[test]
fn a_file_that_vanishes_before_publishing_stops_the_snapshot() {
    let env = Env::new();
    for name in ["a", "b", "c"] {
        env.write(&format!("docs/{name}.txt"), name);
    }
    let mut session = env.session();
    // One at a time, so that nothing is written while the folder is being deleted.
    session.config.jobs = Jobs::new(1).unwrap();
    let objects = env.repo().join("objects");
    // A rename that the share did not keep: everything stored so far is gone when the run looks again.
    session.progress = Progress::new(move |event| {
        if matches!(event, Event::FileDone(..)) {
            let _ = fs::remove_dir_all(&objects);
        }
    });
    let options = Options { dry_run: false, rehash: false, strict: false, break_lock: false, now: Utc::now() };
    let error = backup::run(&session, options).unwrap_err();

    assert_eq!(error.downcast_ref::<Failure>().map(|failure| failure.code), Some(Code::Repository), "{error:#}");
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(env.count(folder), 0, "{folder}");
    }
}

fn write_lock(env: &Env, name: &str, host: &str, pid: u32) {
    let text = format!("{{\"host\":\"{host}\",\"pid\":{pid},\"started_at\":\"2026-12-20T00:00:00Z\"}}");
    env.write(&format!("nas/repo/locks/{name}"), &text);
}

/// The pid of a process that has just ended.
fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

#[test]
fn the_lock_of_a_crashed_run_of_this_host_is_replaced_and_no_other_is_touched() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    let dead = dead_pid();

    // A killed backup, and a killed cleanup, both of this host.
    for name in ["testmac.lock", "repository.maintenance"] {
        write_lock(&env, name, "testmac", dead);
        let run = env.run(&["backup"]).exits(2);
        assert!(run.err.contains("replaced the lock of a crashed run"), "{name}: {}", run.err);
        assert_eq!(env.count("locks"), 0, "{name}");
        env.write("docs/a.txt", name);
    }
    assert_eq!(env.count("snapshots"), 2);

    // Another host's lock is not ours to judge, even when its pid is not running here.
    write_lock(&env, "othermac.lock", "othermac", dead);
    let run = env.run(&["--json", "cleanup", "--keep-days", "1", "--yes"]).exits(1);
    assert_eq!(run.json()["code"], "locked");
    assert!(env.exists("nas/repo/locks/othermac.lock"));

    // A lock killed before it could say who holds it is replaced; one that says something odd is not judged.
    env.remove("nas/repo/locks/othermac.lock");
    env.write("nas/repo/locks/testmac.lock", "");
    env.write("docs/a.txt", "after an empty lock");
    let run = env.run(&["backup"]).exits(2);
    assert!(run.err.contains("it was empty"), "{}", run.err);
    env.write("nas/repo/locks/testmac.lock", "not a lock");
    env.run(&["backup"]).exits(1);
    assert!(env.exists("nas/repo/locks/testmac.lock"));
}
