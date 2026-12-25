//! `cleanup` and `compress` over months of history, with chosen dates.

mod support;

use chrono::{DateTime, Local, TimeDelta, Utc};
use chronocopy::commands::{cleanup, compress};
use support::{Env, at, back_up_at};

fn days_ago(days: i64) -> DateTime<Utc> {
    Utc::now() - TimeDelta::days(days)
}

fn back_up(env: &Env, days: i64) {
    back_up_at(env, days_ago(days));
}

fn squeeze(env: &Env, after_days: u32, dry_run: bool) -> compress::CompressReport {
    let options = compress::Options { after_days: Some(after_days), dry_run, break_lock: false, now: Utc::now() };
    compress::run(&env.session(), options).unwrap()
}

fn clean(env: &Env, keep_days: u32, dry_run: bool) -> cleanup::CleanupReport {
    let options =
        cleanup::Options { keep_days: Some(keep_days), dry_run, break_lock: false, sweep: false, now: Utc::now() };
    cleanup::run(&env.session(), options).unwrap()
}

#[test]
fn keeps_every_date_of_the_window_restorable() {
    let env = Env::new();
    env.write("docs/a.txt", "very old");
    env.write("docs/gone.txt", "deleted long ago");
    back_up(&env, 200);
    env.remove("docs/gone.txt");
    env.write("docs/a.txt", "current at the start of the window");
    back_up(&env, 100);
    env.write("docs/a.txt", "newest");
    back_up(&env, 10);

    let preview = clean(&env, 90, true);
    assert_eq!(preview.snapshots_removed.len(), 1);
    assert_eq!(preview.deleted_files_expired.len(), 1);
    assert_eq!(env.count("snapshots"), 3, "a dry run changes nothing");

    let report = clean(&env, 90, false);
    assert_eq!(report.freed.files, 2);
    assert_eq!(env.count("snapshots"), 2);
    assert_eq!(env.count("objects"), 2);
    env.run(&["check"]).exits(0);

    // Sixty days ago is between the two backups that remain.
    let date = days_ago(60).format("%Y-%m-%d").to_string();
    env.run(&["restore", "--date", &date, "--to", &env.to("out")]).exits(0);
    assert_eq!(env.read("out/docs/a.txt"), "current at the start of the window");
    assert!(env.run(&["--json", "ls", "--deleted"]).json()["files"].as_array().unwrap().is_empty());
}

#[test]
fn a_deleted_file_is_kept_for_the_period_after_its_deletion() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    env.write("docs/gone.txt", "kept");
    back_up(&env, 100);
    env.remove("docs/gone.txt");
    back_up(&env, 50);
    env.write("docs/a.txt", "a2");
    back_up(&env, 1);

    let report = clean(&env, 90, false);
    assert!(report.deleted_files_expired.is_empty() && report.snapshots_removed.is_empty());
    let report = clean(&env, 40, false);
    assert_eq!(report.deleted_files_expired.len(), 1);
    assert_eq!(report.snapshots_removed.len(), 1);
    env.run(&["check"]).exits(0);
    assert!(env.run(&["--json", "ls", "--deleted"]).json()["files"].as_array().unwrap().is_empty());
}

#[test]
fn only_a_sweep_removes_what_no_history_ever_named() {
    let env = Env::new();
    env.write("docs/a.txt", "old");
    back_up(&env, 200);
    env.write("docs/a.txt", "newer");
    back_up(&env, 100);
    let hex = blake3::hash(b"left by an interrupted run").to_hex().to_string();
    let orphan = env.repo().join("objects").join(&hex[..2]).join(&hex[2..4]).join(&hex);
    std::fs::create_dir_all(orphan.parent().unwrap()).unwrap();
    std::fs::write(&orphan, "left by an interrupted run").unwrap();

    let report = env.run(&["--json", "cleanup", "--keep-days", "90", "--yes"]).exits(0).json();
    assert_eq!(report["freed"]["files"], 1, "the version of the removed snapshot");
    assert!(orphan.exists());

    let report = env.run(&["--json", "cleanup", "--keep-days", "90", "--sweep", "--yes"]).exits(0).json();
    assert_eq!(report["freed"]["files"], 1);
    assert!(!orphan.exists());
    env.run(&["check"]).exits(0);
}

#[test]
fn an_older_day_is_reduced_to_its_last_snapshot() {
    let env = Env::new();
    env.write("docs/a.txt", "morning");
    back_up_at(&env, at(10, 9));
    env.write("docs/a.txt", "noon, longer");
    env.write("docs/brief.txt", "made and deleted that day");
    back_up_at(&env, at(10, 12));
    env.write("docs/a.txt", "the end of that day");
    env.remove("docs/brief.txt");
    back_up_at(&env, at(10, 15));
    env.write("docs/a.txt", "the day after");
    back_up_at(&env, at(9, 9));

    assert!(squeeze(&env, 10, false).snapshots_removed.is_empty(), "that day still keeps everything");
    let preview = squeeze(&env, 7, true);
    assert_eq!(preview.snapshots_removed.len(), 2);
    assert_eq!(preview.versions_removed, 2);
    assert_eq!(preview.files.iter().map(ToString::to_string).collect::<Vec<_>>(), ["docs/a.txt"]);
    assert_eq!((env.count("snapshots"), env.count("objects")), (4, 5), "a dry run changes nothing");

    let report = squeeze(&env, 7, false);
    assert_eq!(report.freed.files, 2);
    assert_eq!((env.count("snapshots"), env.count("objects")), (2, 3));
    env.run(&["check"]).exits(0);

    let date = at(10, 9).with_timezone(&Local).format("%Y-%m-%d").to_string();
    env.run(&["restore", "--date", &date, "--to", &env.to("out")]).exits(0);
    assert_eq!(env.read("out/docs/a.txt"), "the end of that day");
    let deleted = env.run(&["--json", "ls", "--deleted"]).json();
    assert_eq!(deleted["files"][0]["path"], "brief.txt");
    assert!(squeeze(&env, 7, false).snapshots_removed.is_empty());
}

#[test]
fn compress_with_nothing_to_remove_reads_no_manifest() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    back_up_at(&env, at(10, 9));
    env.write("docs/a.txt", "a2");
    back_up_at(&env, at(9, 9));
    for entry in std::fs::read_dir(env.repo().join("snapshots/testmac")).unwrap() {
        std::fs::write(entry.unwrap().path(), "not a manifest").unwrap();
    }

    let report = env.run(&["--json", "compress", "--after-days", "0", "--yes"]).exits(0).json();
    assert_eq!(report["snapshots_removed"], serde_json::json!([]));
    assert_eq!((env.count("snapshots"), env.count("objects")), (2, 2));
}

#[test]
fn compress_takes_the_days_from_the_config_and_drops_a_current_copy_that_nothing_names() {
    let env = Env::new();
    let settings = "[large_files]\ndefault_limit = \"10B\"\n[retention]\ncompress_after_days = 3\n";
    env.configure(settings);
    env.write("dev/big.bin", "far more than ten bytes");
    env.write("dev/a.txt", "a");
    back_up_at(&env, at(10, 9));
    // The line goes into the last source, `dev`, which then leaves the large file out.
    env.configure(&format!("include = [\"*.txt\"]\n{settings}"));
    env.write("dev/a.txt", "a2");
    back_up_at(&env, at(10, 15));
    assert_eq!(env.count("current"), 1);

    let report = env.run(&["--json", "compress", "--yes"]).exits(0).json();
    assert_eq!((&report["after_days"], &report["versions_removed"]), (&3.into(), &2.into()));
    assert_eq!(env.count("current"), 0);
    env.run(&["check"]).exits(0);
}
