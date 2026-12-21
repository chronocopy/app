//! Storing several files at once must behave like storing one at a time.

mod support;

use std::{fs, os::unix::fs::PermissionsExt};

use chrono::{DateTime, Utc};
use chronocopy::{
    commands::session::Session,
    commands::{
        backup::{self, Options},
        progress::{Event, Outcome, Progress},
    },
    domain::{
        failure::{Code, Failure},
        types::Jobs,
    },
};
use serde_json::Value;
use support::{Env, noise};

fn options(now: DateTime<Utc>) -> Options {
    Options { dry_run: false, rehash: false, strict: false, break_lock: false, now }
}

fn session(env: &Env, jobs: u32) -> Session {
    let mut session = env.session();
    session.config.jobs = Jobs::new(jobs).unwrap();
    session
}

/// Forty files of different sizes, every fourth with the content of its neighbour.
fn fill(env: &Env) {
    for n in 0..40u64 {
        let seed = if n % 4 == 3 { n - 1 } else { n };
        env.write_bytes(&format!("docs/{}/f{n:02}.bin", n % 3), &noise(seed, 1000 + seed as usize * 997));
    }
}

fn run(jobs: u32, now: DateTime<Utc>) -> (Env, Value, Vec<Outcome>) {
    let env = Env::new();
    fill(&env);
    let mut session = session(&env, jobs);
    let outcomes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = outcomes.clone();
    session.progress = Progress::new(move |event| {
        if let Event::FileDone(_, outcome) = event {
            seen.borrow_mut().push(outcome);
        }
    });
    let report = backup::run(&session, options(now)).unwrap();
    let outcomes = outcomes.borrow().clone();
    (env, serde_json::to_value(report).unwrap(), outcomes)
}

#[test]
fn several_at_once_give_the_report_of_one_at_a_time() {
    let now = Utc::now();
    let (_one, sequential, _) = run(1, now);
    for _ in 0..5 {
        let (env, parallel, outcomes) = run(8, now);
        assert_eq!(parallel, sequential);
        assert_eq!(outcomes.len(), 40);
        assert_eq!(outcomes.iter().filter(|o| **o == Outcome::AlreadyStored).count(), 10, "twins go up once");
        assert_eq!(env.count("objects"), 30);
        assert_eq!(env.count("tmp"), 0);
        env.run(&["check"]).exits(0);
    }
}

#[test]
fn a_failed_write_stops_every_worker_and_leaves_no_snapshot() {
    let env = Env::new();
    fill(&env);
    let objects = env.repo().join("objects");
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o555)).unwrap();
    let error = backup::run(&session(&env, 8), options(Utc::now())).unwrap_err();
    fs::set_permissions(&objects, fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(error.downcast_ref::<Failure>().map(|failure| failure.code), Some(Code::Repository), "{error:#}");
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(env.count(folder), 0, "{folder}");
    }
}

#[test]
fn ctrl_c_with_several_at_once_leaves_no_snapshot() {
    let env = Env::new();
    fill(&env);
    let mut session = session(&env, 4);
    let interrupt = session.interrupt.clone();
    session.progress = Progress::new(move |event| {
        if matches!(event, Event::FileDone(..)) {
            interrupt.raise();
        }
    });
    let result = backup::run(&session, options(Utc::now()));

    let error = result.unwrap_err();
    assert_eq!(error.downcast_ref::<Failure>().map(|failure| failure.code), Some(Code::Interrupted));
    for folder in ["snapshots", "inventory", "tmp", "locks"] {
        assert_eq!(env.count(folder), 0, "{folder}");
    }
}
