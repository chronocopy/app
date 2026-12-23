//! `repo speedtest` reports both sets of files and leaves the repository as it found it.

mod support;

use std::{fs, os::unix::fs::PermissionsExt, process::Command};

use chronocopy::domain::types::HostName;
use support::Env;

const SMALL: [&str; 4] = ["repo", "speedtest", "--size", "200KB"];

fn left_behind(env: &Env) -> usize {
    ["tmp", "locks", "objects", "current", "snapshots", "inventory"].iter().map(|folder| env.count(folder)).sum()
}

#[test]
fn both_sets_are_measured_and_nothing_stays() {
    let env = Env::new();
    let report = env.run_json(&[&SMALL[..], &["--count", "3"]].concat()).exits(0).json();

    assert_eq!(report["schema"], "chronocopy.speedtest/1");
    for (name, files, file_size) in [("large", 1, 200_000), ("small", 1000, 200)] {
        let measured = &report[name];
        assert_eq!((measured["files"].as_u64(), measured["file_size"].as_u64()), (Some(files), Some(file_size)));
        let runs = measured["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 3, "{name}");
        for speed in runs.iter().chain([&measured["average"]]) {
            assert!(speed["write_bytes_per_second"].as_u64().unwrap() > 0, "{speed}");
            assert!(speed["read_bytes_per_second"].as_u64().unwrap() > 0, "{speed}");
        }
    }
    assert_eq!(left_behind(&env), 0);
}

#[test]
fn the_text_shows_two_rounds_of_each_unless_told_otherwise() {
    let env = Env::new();
    let run = env.run(&SMALL).exits(0);

    assert!(run.out.contains("Large file: 200.0 KB, 1 stream"), "{}", run.out);
    assert!(run.out.contains("Small files: 1,000 × 200 B, 4 at a time"), "{}", run.out);
    for row in ["\n  1 ", "\n  2 ", "\n  average "] {
        assert_eq!(run.out.matches(row).count(), 2, "{row:?}: {}", run.out);
    }
    assert!(!run.out.contains("\n  3 ") && run.out.contains("files/s"), "{}", run.out);
    assert!(run.err.contains("Writing the small files…"), "{}", run.err);
}

#[test]
fn it_needs_no_more_open_files_than_a_mac_terminal_allows() {
    let env = Env::new();
    let command = env.command(&[&SMALL[..], &["--count", "1"]].concat());
    let output = Command::new("sh")
        .args(["-c", "ulimit -n 64 && exec \"$@\"", "sh"])
        .arg(command.get_program())
        .args(command.get_args())
        .envs(command.get_envs().filter_map(|(name, value)| Some((name, value?))))
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn values_out_of_range_are_refused() {
    let env = Env::new();
    for arguments in [["--count", "0"], ["--count", "9"], ["--size", "999"], ["--size", "lots"]] {
        let run = env.run_json(&[&["repo", "speedtest"], &arguments[..]].concat()).exits(1);
        assert_eq!(run.json()["code"], "usage", "{arguments:?}");
    }
    assert_eq!(left_behind(&env), 0);
}

#[test]
fn a_failed_write_is_a_repository_error_and_leaves_nothing() {
    let env = Env::new();
    let temporary = env.repo().join("tmp");
    fs::set_permissions(&temporary, fs::Permissions::from_mode(0o555)).unwrap();
    let run = env.run_json(&SMALL).exits(1);
    fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(run.json()["code"], "repository", "{}", run.out);
    assert_eq!(left_behind(&env), 0);
}

#[test]
fn it_does_not_run_during_maintenance() {
    let env = Env::new();
    let session = env.session();
    let _theirs = session.repo.lock_for_maintenance(&HostName::parse("othermac").unwrap(), false).unwrap();

    let run = env.run_json(&SMALL).exits(1);
    assert_eq!(run.json()["code"], "locked", "{}", run.out);
    assert_eq!(env.count("tmp"), 0);
}
