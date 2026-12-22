//! `backup --maintain`: what a scheduled run deletes on its own, and when it must not.

mod support;

use std::{
    fs::{self, File},
    path::PathBuf,
};

use chrono::{Days, Local, TimeDelta, TimeZone, Utc};
use chronocopy::{commands::backup, domain::types::HostName};
use support::{Env, Run};

// From hour 0, so that the tests do not depend on the time of day.
const RUN: [&str; 4] = ["backup", "--timestamp", "--maintain", "0"];
const COMPRESSED: &str = "maintenance: compress done";
const CLEANED: &str = "maintenance: cleanup done";

/// Two snapshots on one day three days ago, so that `compress` has one to remove, and one backup waiting.
fn world() -> Env {
    let env = Env::new();
    env.configure("[retention]\nkeep_days = 90\ncompress_after_days = 1\n");
    let day = Local::now().date_naive().checked_sub_days(Days::new(3)).unwrap();
    let noon = Local.from_local_datetime(&day.and_hms_opt(12, 0, 0).unwrap()).unwrap().with_timezone(&Utc);
    for (minutes, content) in [(0, "first"), (1, "second")] {
        env.write("docs/a.txt", content);
        let now = noon + TimeDelta::minutes(minutes);
        let options = backup::Options { dry_run: false, rehash: false, strict: false, break_lock: false, now };
        backup::run(&env.session(), options).unwrap();
    }
    env
}

fn log_path(env: &Env) -> PathBuf {
    env.path("Library/Logs/chronocopy.log")
}

/// Runs like the launchd agent does, with both outputs appended to the log, and returns what was added.
fn scheduled(env: &Env, arguments: &[&str]) -> Run {
    let path = log_path(env);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let before = fs::read_to_string(&path).unwrap_or_default().len();
    let log = File::options().create(true).append(true).open(&path).unwrap();
    let status = env.command(arguments).stdout(log.try_clone().unwrap()).stderr(log).status().unwrap();
    let out = fs::read_to_string(&path).unwrap()[before..].to_string();
    Run { code: status.code().unwrap(), out, err: String::new() }
}

#[test]
fn the_upkeep_runs_once_and_then_waits() {
    let env = world();
    let first = scheduled(&env, &RUN).exits(0).out;
    assert!(first.contains("Removed 1 snapshots and 1 file versions"), "{first}");
    assert!(first.contains(COMPRESSED) && first.contains(CLEANED), "{first}");
    // The stored copy of "first" is gone, the one of "second" is not.
    assert_eq!(env.count("objects"), 1);

    let second = scheduled(&env, &RUN).exits(0).out;
    assert!(!second.contains("maintenance:") && !second.contains("Removed"), "{second}");
}

#[test]
fn without_the_flag_nothing_is_deleted() {
    let env = world();
    scheduled(&env, &["backup", "--timestamp"]).exits(0);
    assert_eq!((env.count("snapshots"), env.count("objects")), (2, 2));
}

#[test]
fn a_busy_repository_puts_the_upkeep_off() {
    let env = world();
    let session = env.session();
    let theirs = session.repo.lock_for_backup(&HostName::parse("othermac").unwrap(), false).unwrap();

    let run = scheduled(&env, &RUN).exits(2).out;
    assert!(run.contains("compress is put off to the next run") && run.contains("othermac"), "{run}");
    assert!(run.contains("cleanup is put off") && !run.contains(COMPRESSED) && !run.contains(CLEANED), "{run}");
    assert_eq!((env.count("snapshots"), env.count("locks")), (2, 1), "their lock stays");

    drop(theirs);
    assert!(scheduled(&env, &RUN).exits(0).out.contains(COMPRESSED));
}

#[test]
fn a_failed_backup_runs_no_upkeep() {
    let env = world();
    fs::remove_dir_all(env.path("dev")).unwrap();
    let run = scheduled(&env, &[&RUN[..], &["--strict"]].concat()).exits(1).out;
    assert!(!run.contains("maintenance:"), "{run}");
    assert_eq!(env.count("snapshots"), 2);
}

#[test]
fn an_unreadable_manifest_stops_the_upkeep_after_the_backup() {
    let env = world();
    let folder = env.repo().join("snapshots/testmac");
    let mut snapshots: Vec<_> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).collect();
    snapshots.sort();
    fs::write(&snapshots[0], "damaged").unwrap();

    let run = scheduled(&env, &RUN).exits(1).out;
    assert!(run.contains("Copied: ") && run.contains("error: cannot read manifest"), "{run}");
    assert!(!run.contains("maintenance:"), "{run}");
    assert_eq!((env.count("snapshots"), env.count("objects")), (2, 2));
}

#[test]
fn the_flag_needs_a_log_to_remember_in() {
    let env = world();
    env.run(&["backup", "--maintain"]).exits(1);
    env.run(&[&RUN[..], &["--dry-run"]].concat()).exits(1);
    let refused = env.run_json(&RUN).exits(1).json();
    assert_eq!(refused["code"], "usage");
    assert_eq!(env.count("snapshots"), 2);
}

#[test]
fn schedule_install_says_what_it_would_delete_with() {
    let env = world();
    let install = ["schedule", "install", "--maintain", "--dry-run"];
    // A cargo-built program draws a signature warning, so the exit code is not the point here.
    let report = env.run_json(&install).json();
    assert_eq!(report["maintain"], serde_json::json!(["compress", "cleanup"]));
    assert_eq!(report["maintain_hour"], 9);
    let command = report["command"].as_array().unwrap();
    assert_eq!(command[command.len() - 2..], ["--maintain", "9"]);
    let text = env.run(&install).out;
    assert!(text.contains("from 09:00 on") && text.contains("deleting from the NAS without asking"), "{text}");

    let at = |extra: &[&'static str]| [&["schedule", "install", "--dry-run", "--maintain"], extra].concat();
    assert_eq!(env.run_json(&at(&["13"])).json()["maintain_hour"], 13);
    env.run(&at(&["24"])).exits(1);
    // Once a day means at midnight, which is before the default hour.
    let late = env.run(&at(&["--every", "24"])).exits(1);
    assert!(late.err.contains("the last run of a day is at 00:00"), "{}", late.err);
    assert_eq!(
        env.run_json(&[&["schedule", "install", "--dry-run"][..], &["--every", "24", "--maintain", "0"]].concat())
            .json()["maintain_hour"],
        0
    );

    env.configure("[retention]\ncompress_after_days = 3\n");
    assert_eq!(env.run_json(&install).json()["maintain"], serde_json::json!(["compress"]));

    env.configure("");
    assert!(env.run(&install).exits(1).err.contains("--maintain has nothing to do"));
}
