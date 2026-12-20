//! `cleanup` over months of history, with chosen dates.

mod support;

use chrono::{DateTime, TimeDelta, Utc};
use chronocopy::commands::{backup, cleanup};
use support::Env;

fn days_ago(days: i64) -> DateTime<Utc> {
    Utc::now() - TimeDelta::days(days)
}

fn back_up(env: &Env, days: i64) {
    let options =
        backup::Options { dry_run: false, rehash: false, strict: false, break_lock: false, now: days_ago(days) };
    backup::run(&env.session(), options).unwrap();
}

fn clean(env: &Env, keep_days: u32, dry_run: bool) -> cleanup::CleanupReport {
    let options = cleanup::Options { keep_days: Some(keep_days), dry_run, break_lock: false, now: Utc::now() };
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
