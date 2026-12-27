//! `check`: is everything the manifests refer to still there and intact? With `--repair`, what is not is
//! written again from this Mac.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;

use super::{
    Count, Report,
    backup::{cannot_write, concerns_one_file, retried},
    progress::{Event, Outcome, Stage},
    session::Session,
};
use crate::{
    domain::{
        attributes::Value,
        failure::Exit,
        manifest::Manifest,
        refs::{self, Expected, LiveSet, StoredFile},
        types::{ContentHash, FileKey, HostName},
    },
    infra::{
        config::Source,
        files::{Copied, CopyError, hash_file, mtime_nanos, read_attribute, read_attributes, same_time},
        repo::Repo,
        scan::would_back_up,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Only existence and size.
    pub quick: bool,
    /// Write missing and damaged files again from this Mac.
    pub repair: bool,
    /// Only with `repair`, which is the only case that takes a lock.
    pub break_lock: bool,
}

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
    /// Were missing or damaged, and `--repair` has written them again.
    pub repaired: Vec<Problem>,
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

/// A stored file that is missing or damaged.
struct Broken {
    file: StoredFile,
    expected: Expected,
    missing: bool,
}

/// The backed-up files that need one stored file.
type Users = BTreeSet<(HostName, FileKey)>;

/// Who needs each of `wanted`. Reads every manifest again, which is why `run` only asks when something is wrong.
fn users(session: &Session, wanted: &BTreeSet<&StoredFile>) -> Result<BTreeMap<StoredFile, Users>> {
    let repo: &Repo = &session.repo;
    let mut users: BTreeMap<StoredFile, Users> = BTreeMap::new();
    for host in repo.hosts()? {
        let mut visit = |manifest: &Manifest| {
            for (key, file, _) in refs::of_manifest(manifest) {
                if wanted.contains(&file) {
                    users.entry(file).or_default().insert((host.clone(), key.clone()));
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

/// The path inside the repository.
fn stored(repo: &Repo, file: &StoredFile) -> String {
    let path = repo.path_of(file);
    path.strip_prefix(repo.root()).unwrap_or(&path).display().to_string()
}

/// The bytes of the large attribute of `path` that has this hash, if it has one.
fn attribute(path: &Path, hash: ContentHash) -> Option<Vec<u8>> {
    let attributes = read_attributes(path).ok()?;
    let (name, _) =
        attributes.iter().find(|(_, value)| matches!(value, Value::Object { hash: found, .. } if *found == hash))?;
    let bytes = read_attribute(path, name).ok().flatten()?;
    (ContentHash::from(blake3::hash(&bytes)) == hash).then_some(bytes)
}

/// Writes `broken` again from a file or folder of this Mac that still has its content. `false` leaves it as it
/// is: there is no such file, or a warning says what went wrong.
fn repair(session: &Session, broken: &Broken, users: &Users, warnings: &mut Vec<String>) -> Result<bool> {
    let Session { repo, config, .. } = session;
    let Broken { file, expected, .. } = broken;
    for (_, key) in users.iter().filter(|(host, _)| *host == config.host) {
        session.interrupt.check()?;
        let Some(source) = Source::find(&config.sources, &key.source) else { continue };
        let path = source.path.join(key.path.as_str());
        if !would_back_up(source, key.path.as_str()) {
            continue;
        }
        // The stored file is either the content of this file or one of its large attributes.
        let value = match file {
            StoredFile::Object(hash) => attribute(&path, *hash).map(|bytes| (*hash, bytes)),
            StoredFile::Current(..) => None,
        };
        let written = if let Some((hash, bytes)) = value {
            retried(|| repo.put_bytes(hash, &bytes).map_err(CopyError::Destination))
        } else {
            let candidate = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == expected.size);
            if !candidate {
                continue;
            }
            match hash_file(&path, |count| session.progress.bytes(0, Stage::Reading, count)) {
                Ok(hash) if hash == expected.hash => {}
                Ok(_) => continue,
                Err(error) => {
                    warnings.push(format!("cannot read {key} to repair with it: {error}"));
                    continue;
                }
            }
            let copying = |count| session.progress.bytes(0, Stage::Copying, count);
            let complete = |copied: &Copied| copied.hash == expected.hash && copied.size == expected.size;
            retried(|| match file {
                StoredFile::Object(hash) => repo.put_object(&path, *hash, expected.mtime, &copying, complete),
                StoredFile::Current(..) => repo.put(&path, file, expected.mtime, &copying, complete),
            })
            .map(drop)
        };
        match written {
            Ok(()) if matches!(inspect(session, file, *expected, false), State::Good) => return Ok(true),
            Ok(()) => {
                let name = stored(repo, file);
                warnings.push(format!("{name} was written again, but does not read back as it should"));
                return Ok(false);
            }
            Err(CopyError::Source(error)) => warnings.push(format!("cannot read {key} to repair with it: {error}")),
            Err(CopyError::Changed) => warnings.push(format!("{key} changed while it was read to repair with it")),
            Err(CopyError::Destination(error)) if concerns_one_file(error.kind()) => {
                warnings.push(format!("cannot repair {} on the share: {error}", stored(repo, file)));
                return Ok(false);
            }
            Err(CopyError::Destination(error)) => return Err(cannot_write(&error, "run the check again")),
        }
    }
    Ok(false)
}

/// Repairs what was asked for, and lists each broken file as repaired or as still missing or damaged.
fn settle(
    session: &Session,
    broken: &[Broken],
    names: &BTreeMap<StoredFile, String>,
    repairing: bool,
    report: &mut CheckReport,
) -> Result<()> {
    let users = users(session, &broken.iter().map(|broken| &broken.file).collect())?;
    if repairing {
        session.progress.emit(Event::Phase("Repairing…"));
        let bytes = broken.iter().map(|broken| broken.expected.size).sum();
        session.progress.emit(Event::Start { files: broken.len() as u64, bytes });
    }
    let none = Users::new();
    // Other Macs that need a file that is still broken, and may have its content.
    let mut elsewhere = BTreeSet::new();
    for broken in broken {
        let users = users.get(&broken.file).unwrap_or(&none);
        let mut repaired = false;
        if repairing {
            let name = names.get(&broken.file).map_or("", String::as_str);
            session.progress.emit(Event::File { id: 0, name, size: broken.expected.size });
            repaired = repair(session, broken, users, &mut report.warnings)?;
            let outcome = match (repaired, broken.missing) {
                (true, _) => Outcome::Done,
                (false, true) => Outcome::Missing,
                (false, false) => Outcome::Damaged,
            };
            session.progress.emit(Event::FileDone(0, outcome));
        }
        let problem = Problem {
            stored: stored(&session.repo, &broken.file),
            used_by: users.iter().map(|(host, key)| format!("{host}: {key}")).collect(),
        };
        if repaired {
            report.repaired.push(problem);
            continue;
        }
        elsewhere.extend(users.iter().map(|(host, _)| host).filter(|host| **host != session.config.host).cloned());
        if broken.missing {
            report.missing.push(problem);
        } else {
            report.damaged.push(problem);
        }
    }
    if repairing && !elsewhere.is_empty() {
        let hosts: Vec<_> = elsewhere.iter().map(HostName::as_str).collect();
        report.warnings.push(format!(
            "what is left may be repaired by running `chronocopy check --repair` on {}",
            hosts.join(", ")
        ));
    }
    Ok(())
}

pub fn run(session: &Session, options: Options) -> Result<CheckReport> {
    let Session { repo, config, .. } = session;
    let Options { quick, repair, break_lock } = options;
    // Held to the end, so that no backup or cleanup changes what is being repaired.
    let lock = repair.then(|| repo.lock_for_backup(&config.host, break_lock)).transpose()?;
    let mut report = CheckReport {
        quick,
        checked: Count::default(),
        manifests: 0,
        missing: vec![],
        damaged: vec![],
        repaired: vec![],
        unreadable: vec![],
        warnings: lock.iter().flat_map(|lock| lock.recovered.iter().cloned()).collect(),
    };
    session.progress.emit(Event::Phase("Reading snapshots…"));
    let mut live = LiveSet::default();
    // One user of each file is enough to name it in the progress line; the rest are looked up for
    // the files that turn out to have a problem.
    let mut first_user: BTreeMap<StoredFile, String> = BTreeMap::new();
    for host in repo.hosts()? {
        let mut add = |manifest: Manifest| {
            live.add_manifest(&manifest);
            for (key, file, _) in refs::of_manifest(&manifest) {
                first_user.entry(file).or_insert_with(|| format!("{host}: {key}"));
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

    let mut broken = Vec::new();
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
        match state {
            State::Good => {}
            State::Missing | State::Damaged => {
                let missing = matches!(state, State::Missing);
                broken.push(Broken { file: file.clone(), expected, missing });
            }
            State::Newer => report.warnings.push(format!(
                "{} is newer than the last snapshot (interrupted backup); run `chronocopy backup`",
                stored(repo, file)
            )),
        }
    }
    if !broken.is_empty() {
        settle(session, &broken, &first_user, repair, &mut report)?;
    }
    Ok(report)
}
