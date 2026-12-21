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
        failure::Exit,
        manifest::Manifest,
        refs::{Expected, LiveSet, StoredFile},
    },
    infra::{
        files::{hash_file, mtime_nanos, same_time},
        repo::Repo,
    },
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
    /// Snapshot manifests and inventories that were read and verified.
    pub manifests: u64,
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

    fn exit_code(&self) -> Exit {
        if !(self.missing.is_empty() && self.damaged.is_empty() && self.unreadable.is_empty()) {
            Exit::Damaged
        } else if self.warnings.is_empty() {
            Exit::Success
        } else {
            Exit::Warnings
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
    let read = |count| session.progress.bytes(0, Stage::Checking, count);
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

/// The backed-up files that need each of `wanted`, as `host: source/path`. Reads every manifest again,
/// which is why `run` only asks when something is wrong.
fn users(session: &Session, wanted: &BTreeSet<StoredFile>) -> Result<BTreeMap<StoredFile, BTreeSet<String>>> {
    let repo: &Repo = &session.repo;
    let mut users: BTreeMap<StoredFile, BTreeSet<String>> = BTreeMap::new();
    for host in repo.hosts()? {
        let mut visit = |manifest: &Manifest| {
            for entry in manifest.stored() {
                let file = StoredFile::of(&host, entry);
                if wanted.contains(&file) {
                    users.entry(file).or_default().insert(format!("{host}: {}", entry.key));
                }
            }
        };
        for id in repo.snapshot_ids(&host)? {
            session.interrupt.check()?;
            // What cannot be read has been reported already.
            repo.load(&host, id).iter().for_each(&mut visit);
        }
        if let Ok(Some(inventory)) = repo.inventory_file(&host) {
            visit(&inventory);
        }
    }
    Ok(users)
}

pub fn run(session: &Session, quick: bool) -> Result<CheckReport> {
    let repo = &session.repo;
    let mut report = CheckReport {
        quick,
        checked: Count::default(),
        manifests: 0,
        missing: vec![],
        damaged: vec![],
        unreadable: vec![],
        warnings: vec![],
    };
    session.progress.emit(Event::Phase("Reading snapshots…"));
    let mut live = LiveSet::default();
    // One user of each file is enough to name it in the progress line; the rest are looked up for
    // the files that turn out to have a problem.
    let mut first_user: BTreeMap<StoredFile, String> = BTreeMap::new();
    for host in repo.hosts()? {
        let mut add = |manifest: Manifest| {
            live.add(&manifest, manifest.stored());
            for entry in manifest.stored() {
                first_user.entry(StoredFile::of(&host, entry)).or_insert_with(|| format!("{host}: {}", entry.key));
            }
        };
        let ids = repo.snapshot_ids(&host)?;
        for &id in &ids {
            session.interrupt.check()?;
            match repo.load(&host, id) {
                Ok(manifest) => {
                    report.manifests += 1;
                    add(manifest);
                }
                Err(error) => report.unreadable.push(format!("{error:#}")),
            }
        }
        let inventory = match repo.inventory_file(&host) {
            Ok(inventory) => inventory,
            Err(error) => {
                report.unreadable.push(format!("{error:#}"));
                continue;
            }
        };
        // A run killed between writing the snapshot and the inventory; the next backup corrects it.
        if let Some(&newest) = ids.last()
            && inventory.as_ref().is_none_or(|inventory| inventory.id < newest)
        {
            report.warnings.push(format!(
                "the inventory of {host} is behind snapshot {newest} (an interrupted backup); run `chronocopy backup`"
            ));
        }
        if let Some(manifest) = inventory {
            report.manifests += 1;
            add(manifest);
        }
    }

    let (mut missing, mut damaged) = (Vec::new(), Vec::new());
    let files = live.iter().count() as u64;
    session.progress.emit(Event::Start { files, bytes: if quick { 0 } else { live.size() } });
    for (file, expected) in live.iter() {
        session.interrupt.check()?;
        report.checked.add(expected.size);
        let name = first_user.get(file).map_or("", String::as_str);
        session.progress.emit(Event::File { id: 0, name, size: expected.size });
        let state = inspect(session, file, expected, quick);
        session.progress.emit(Event::FileDone(
            0,
            match state {
                State::Good => Outcome::Done,
                State::Missing => Outcome::Missing,
                State::Damaged => Outcome::Damaged,
                State::Newer => Outcome::Newer,
            },
        ));
        let problem = || {
            let path = repo.path_of(file);
            Problem { stored: path.strip_prefix(repo.root()).unwrap_or(&path).display().to_string(), used_by: vec![] }
        };
        match state {
            State::Good => {}
            State::Missing => {
                report.missing.push(problem());
                missing.push(file.clone());
            }
            State::Damaged => {
                report.damaged.push(problem());
                damaged.push(file.clone());
            }
            State::Newer => report.warnings.push(format!(
                "{} is newer than the last snapshot (interrupted backup); run `chronocopy backup`",
                problem().stored
            )),
        }
    }
    if !(missing.is_empty() && damaged.is_empty()) {
        let wanted: BTreeSet<StoredFile> = missing.iter().chain(&damaged).cloned().collect();
        let users = users(session, &wanted)?;
        let fill = |problems: &mut [Problem], files: &[StoredFile]| {
            for (problem, file) in problems.iter_mut().zip(files) {
                problem.used_by = users.get(file).into_iter().flatten().cloned().collect();
            }
        };
        fill(&mut report.missing, &missing);
        fill(&mut report.damaged, &damaged);
    }
    Ok(report)
}
