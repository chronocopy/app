//! What a monitoring script relies on: the exit codes, the age of the newest snapshot, the dedup ratio.

mod support;

use std::fs;

use chrono::{TimeDelta, Utc};
use chronocopy::commands::backup;
use support::Env;

fn back_up_days_ago(env: &Env, days: i64) {
    let now = Utc::now() - TimeDelta::days(days);
    let options = backup::Options { dry_run: false, rehash: false, strict: false, break_lock: false, now };
    backup::run(&env.session(), options).unwrap();
}

/// One real case for each number in the table. Scripts depend on all of them, so none may change.
#[test]
fn every_exit_code_has_one_meaning() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    env.run(&["snapshots", "--max-age", "1h"]).exits(5); // 5: there is no snapshot yet
    env.run(&["backup"]).exits(0); // 0
    env.run(&["restore", "--date", "1999-01-01", "--to", &env.to("out")]).exits(1); // 1
    fs::remove_dir_all(env.path("dev")).unwrap();
    env.run(&["backup"]).exits(2); // 2: a missing source
    let object = walkdir::WalkDir::new(env.repo().join("objects"))
        .into_iter()
        .map(Result::unwrap)
        .find(|entry| entry.file_type().is_file())
        .unwrap();
    fs::write(object.path(), "X").unwrap();
    env.run(&["check"]).exits(3); // 3
    env.run(&["purge", "docs"]).exits(4); // 4: no terminal, no --yes

    let error = env.run_json(&["restore", "--date", "1999-01-01", "--to", &env.to("out")]).exits(1).json();
    assert_eq!(error["code"], "not_found");
    let error = env.run_json(&["purge", "docs"]).exits(4).json();
    assert_eq!(error["code"], "confirmation_required");
    env.run(&["--no-such-flag"]).exits(1);
}

#[test]
fn max_age_turns_an_old_newest_snapshot_into_exit_5() {
    let env = Env::new();
    env.write("docs/a.txt", "a");
    back_up_days_ago(&env, 3);

    for command in ["snapshots", "status"] {
        // Without the flag nothing changes, however old the snapshot is.
        let report = env.run_json(&[command]).exits(0).json();
        assert_eq!(report["freshness"]["stale"], false);
        assert_eq!(report["freshness"]["max_age_seconds"], serde_json::Value::Null);
        assert!(report["freshness"]["age_seconds"].as_i64().unwrap() > 2 * 86_400);

        env.run(&[command, "--max-age", "4d"]).exits(0);
        let report = env.run_json(&[command, "--max-age", "26h"]).exits(5).json();
        assert_eq!(report["freshness"]["stale"], true);
        assert_eq!(report["freshness"]["max_age_seconds"], 93_600);
        let text = env.run(&[command, "--max-age", "26h"]).exits(5);
        assert!(text.err.contains("older than --max-age 26h"), "{}", text.err);
    }
    env.run(&["snapshots", "--max-age", "soon"]).exits(1);

    // A fresh backup makes it healthy again.
    env.write("docs/b.txt", "b");
    env.run(&["backup"]).exits(0);
    env.run(&["snapshots", "--max-age", "1h"]).exits(0);
}

#[test]
fn the_dedup_ratio_counts_identical_content_once() {
    let env = Env::new();
    let empty = env.run_json(&["snapshots"]).exits(0).json();
    assert_eq!(empty["dedup"]["ratio"], serde_json::Value::Null);
    assert_eq!(empty["freshness"]["latest"], serde_json::Value::Null);

    env.write("docs/a.txt", "same content");
    env.write("dev/b.txt", "same content");
    env.run(&["backup"]).exits(0);
    env.write("docs/c.txt", "other");
    env.run(&["backup"]).exits(0);

    let list = env.run_json(&["snapshots"]).exits(0).json();
    let (same, other) = ("same content".len() as u64, "other".len() as u64);
    // Snapshot one holds two files, snapshot two holds all three; the content is stored once each.
    assert_eq!(list["dedup"]["logical_bytes"], 4 * same + other);
    assert_eq!(list["dedup"]["unique_bytes"], same + other);
    assert_eq!(list["stored_bytes"], same + other);
    let ratio = list["dedup"]["ratio"].as_f64().unwrap();
    assert!((ratio - (4 * same + other) as f64 / (same + other) as f64).abs() < 1e-9, "{ratio}");

    let status = env.run_json(&["status"]).exits(0).json();
    assert_eq!(status["nas"]["dedup"], list["dedup"]);
    assert!(env.run(&["snapshots"]).exits(0).out.contains("dedup "));
}
