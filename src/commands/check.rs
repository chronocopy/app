//! `check`: is everything the manifests refer to still there and intact?

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;

use super::{
    Count, Report,
    progress::{Event, Outcome, Stage},
    session::Session,
};
use crate::{
    domain::{
        manifest::Manifest,
        refs::{Expected, LiveSet, StoredFile},
    },
    infra::repo::{hash_file, mtime_nanos, same_time},
};

#[derive(Debug, Serialize, JsonSchema)]
pub struct Problem {
    /// Path inside the repository.
    pub stored: String,
    /// The backed-up files that need it, as `host: source/path`.
    pub used_by: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckReport {
    /// Only existence and size were checked.
    pub quick: bool,
    pub checked: Count,
    pub missing: Vec<Problem>,
    pub damaged: Vec<Problem>,
    /// Manifests that cannot be read.
    pub unreadable: Vec<String>,
    pub warnings: Vec<String>,
}

impl Report for CheckReport {
    const SCHEMA: &'static str = "chronocopy.check/1";

    fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn exit_code(&self) -> u8 {
        if !(self.missing.is_empty() && self.damaged.is_empty() && self.unreadable.is_empty()) {
            3
        } else if self.warnings.is_empty() {
            0
        } else {
            2
        }
    }
}

enum State {
    Good,
    Missing,
    Damaged,
    /// An interrupted backup replaced a large file's copy after the last snapshot.
    Newer,
}

fn inspect(session: &Session, file: &StoredFile, expected: Expected, quick: bool) -> State {
    let path = session.repo.path_of(file);
    let Ok(metadata) = fs::metadata(&path) else { return State::Missing };
    let read = |count| session.progress.bytes(Stage::Checking, count);
    let intact =
        metadata.len() == expected.size && (quick || hash_file(&path, read).is_ok_and(|hash| hash == expected.hash));
    if intact {
        return State::Good;
    }
    let mtime = mtime_nanos(&metadata);
    match file {
        StoredFile::Current(..) if mtime > expected.mtime && !same_time(mtime, expected.mtime) => State::Newer,
        _ => State::Damaged,
    }
}

pub fn run(session: &Session, quick: bool) -> Result<CheckReport> {
    let repo = &session.repo;
    let mut report = CheckReport {
        quick,
        checked: Count::default(),
        missing: vec![],
        damaged: vec![],
        unreadable: vec![],
        warnings: vec![],
    };
    session.progress.emit(Event::Phase("Reading snapshots…"));
    let mut live = LiveSet::default();
    let mut users: BTreeMap<StoredFile, BTreeSet<String>> = BTreeMap::new();
    for host in repo.hosts()? {
        let mut add = |manifest: Manifest| {
            live.add(&manifest, manifest.stored());
            for entry in manifest.stored() {
                users.entry(StoredFile::of(&host, entry)).or_default().insert(format!("{host}: {}", entry.key));
            }
        };
        for id in repo.snapshot_ids(&host)? {
            session.interrupt.check()?;
            match repo.load(&host, id) {
                Ok(manifest) => add(manifest),
                Err(error) => report.unreadable.push(format!("{error:#}")),
            }
        }
        match repo.inventory_file(&host) {
            Ok(manifest) => manifest.into_iter().for_each(add),
            Err(error) => report.unreadable.push(format!("{error:#}")),
        }
    }

    let files = live.iter().count() as u64;
    session.progress.emit(Event::Start { files, bytes: if quick { 0 } else { live.size() } });
    for (file, expected) in live.iter() {
        session.interrupt.check()?;
        report.checked.add(expected.size);
        let used_by: Vec<String> = users.get(file).into_iter().flatten().cloned().collect();
        let name = used_by.first().map_or("", String::as_str);
        session.progress.emit(Event::File { name, size: expected.size });
        let state = inspect(session, file, expected, quick);
        session.progress.emit(Event::FileDone(match state {
            State::Good => Outcome::Done,
            State::Missing => Outcome::Missing,
            State::Damaged => Outcome::Damaged,
            State::Newer => Outcome::Newer,
        }));
        let problem = || {
            let path = repo.path_of(file);
            Problem { stored: path.strip_prefix(repo.root()).unwrap_or(&path).display().to_string(), used_by }
        };
        match state {
            State::Good => {}
            State::Missing => report.missing.push(problem()),
            State::Damaged => report.damaged.push(problem()),
            State::Newer => report.warnings.push(format!(
                "{} is newer than the last snapshot (interrupted backup); run `chronocopy backup`",
                problem().stored
            )),
        }
    }
    Ok(report)
}
