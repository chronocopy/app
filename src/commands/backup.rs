//! `backup` and `diff`: the same comparison, with or without copying.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{
    Count, Report,
    progress::{Event, Outcome, Stage},
    session::Session,
};
use crate::{
    domain::{
        failure::{Code, Failure},
        manifest::{FileEntry, Manifest, SourceRoot, Tombstone},
        plan::{Change, Plan, Scanned, Transfer},
        refs::StoredFile,
        types::{ContentHash, RelPath, SnapshotId, SourceName, Store},
    },
    infra::{
        config::Source,
        files::{Copied, CopyError, hash_file, mtime_nanos},
        repo::Repo,
    },
};

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// `diff`, or `backup --dry-run`.
    pub dry_run: bool,
    pub rehash: bool,
    pub strict: bool,
    pub break_lock: bool,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FileChange {
    pub path: RelPath,
    pub size: u64,
    pub store: Store,
}

impl From<&FileEntry> for FileChange {
    fn from(entry: &FileEntry) -> Self {
        Self { path: entry.key.path.clone(), size: entry.size, store: entry.store }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceChanges {
    pub name: SourceName,
    pub added: Vec<FileChange>,
    pub modified: Vec<FileChange>,
    pub deleted: Vec<FileChange>,
    /// Same content, other permissions; nothing is copied.
    pub permissions_changed: Vec<FileChange>,
    pub no_longer_backed_up: Vec<FileChange>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Transferred {
    /// Files that keep history.
    pub history: Count,
    /// Large files with one current copy.
    pub current_only: Count,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct BackupReport {
    pub dry_run: bool,
    /// The snapshot written; absent for a dry run or when nothing changed.
    pub snapshot: Option<SnapshotId>,
    pub sources: Vec<SourceChanges>,
    /// Bytes to copy for a dry run, bytes copied otherwise.
    pub transfer: Transferred,
    pub warnings: Vec<String>,
}

impl Report for BackupReport {
    const SCHEMA: &'static str = "chronocopy.backup/1";

    fn schema(&self) -> &'static str {
        if self.dry_run { "chronocopy.diff/1" } else { Self::SCHEMA }
    }

    fn warnings(&self) -> &[String] {
        &self.warnings
    }
}

impl BackupReport {
    fn source(&mut self, name: &SourceName) -> &mut SourceChanges {
        let found = self.sources.iter().position(|source| &source.name == name);
        let index = found.unwrap_or_else(|| {
            self.sources.push(SourceChanges {
                name: name.clone(),
                added: vec![],
                modified: vec![],
                deleted: vec![],
                permissions_changed: vec![],
                no_longer_backed_up: vec![],
            });
            self.sources.len() - 1
        });
        &mut self.sources[index]
    }

    fn changed(&mut self, transfer: &Transfer) {
        let change = FileChange { path: transfer.key.path.clone(), size: transfer.scanned.size, store: transfer.store };
        let source = self.source(&transfer.key.source);
        match transfer.change {
            Change::Added => source.added.push(change),
            _ => source.modified.push(change),
        }
    }

    fn copied(&mut self, store: Store, size: u64) {
        match store {
            Store::Object => self.transfer.history.add(size),
            Store::Current => self.transfer.current_only.add(size),
        }
    }

    fn permissions(&mut self, entry: &FileEntry) {
        self.source(&entry.key.source).permissions_changed.push(FileChange::from(entry));
    }

    /// What can be told from the plan alone, without reading any file.
    fn planned(&mut self, plan: &Plan) {
        plan.permissions.iter().for_each(|entry| self.permissions(entry));
        let change = FileChange::from;
        for entry in &plan.deleted {
            self.source(&entry.key.source).deleted.push(change(entry));
        }
        for entry in &plan.dropped {
            self.source(&entry.key.source).no_longer_backed_up.push(change(entry));
        }
    }
}

pub fn run(session: &Session, options: Options) -> Result<BackupReport> {
    let Session { repo, config, .. } = session;
    let lock = (!options.dry_run).then(|| repo.lock_for_backup(&config.host, options.break_lock)).transpose()?;
    let previous = repo.inventory(&config.host)?;
    session.progress.emit(Event::Phase("Scanning sources…"));
    let (scan, plan) = session.compare(previous.as_ref(), options.rehash);
    if options.strict && !scan.skipped.is_empty() {
        let message = scan.warnings.join("; ");
        bail!(Failure::new(Code::Error, message, "Fix the source, or run without --strict."));
    }

    let mut report = BackupReport {
        dry_run: options.dry_run,
        snapshot: None,
        sources: vec![],
        transfer: Transferred::default(),
        warnings: scan.warnings,
    };
    report.warnings.extend(lock.iter().flat_map(|lock| lock.recovered.iter().cloned()));
    report.planned(&plan);

    if options.dry_run {
        for transfer in plan.transfers.iter().filter(|t| t.change != Change::Verify) {
            report.changed(transfer);
            report.copied(transfer.store, transfer.scanned.size);
        }
        return Ok(report);
    }

    let mut files = plan.kept;
    // What this run wrote, to be confirmed on the share before a snapshot names it.
    let mut written: Vec<(StoredFile, u64)> = Vec::new();
    session.progress.emit(Event::Start {
        files: plan.transfers.len() as u64,
        bytes: plan.transfers.iter().map(|t| t.scanned.size).sum(),
    });
    for transfer in plan.transfers {
        session.interrupt.check()?;
        let source = source_path(session, &transfer)?;
        session.progress.emit(Event::File { name: &transfer.key.to_string(), size: transfer.scanned.size });
        let stored = store(repo, session, &source, &transfer);
        session.progress.emit(Event::FileDone(match &stored {
            Ok((_, true)) => Outcome::Done,
            Ok((_, false)) => Outcome::AlreadyStored,
            Err(_) => Outcome::Skipped,
        }));
        match stored {
            Ok((hash, copied)) => {
                let Scanned { size, mtime, mode } = transfer.scanned;
                let entry =
                    FileEntry { key: transfer.key.clone(), size, mtime, mode: Some(mode), hash, store: transfer.store };
                // A file that was only touched is recorded, but is not a change worth reporting.
                if transfer.previous.as_ref().is_none_or(|p| p.hash != hash || p.store != transfer.store) {
                    report.changed(&transfer);
                } else if transfer.change != Change::Verify
                    && transfer.previous.as_ref().is_some_and(|p| p.permissions_differ(mode))
                {
                    report.permissions(&entry);
                }
                if copied {
                    report.copied(transfer.store, size);
                    written.push((StoredFile::of(&config.host, &entry), size));
                }
                files.push(entry);
            }
            Err(Failed::Skip(warning)) => {
                report.warnings.push(warning);
                files.extend(transfer.previous);
            }
            Err(Failed::Stop(error)) => return Err(error),
        }
    }
    session.interrupt.check()?;
    confirm_visible(repo, &written)?;

    let mut deleted = plan.tombstones;
    deleted.extend(plan.deleted.into_iter().map(|file| Tombstone { file, deleted_at: options.now }));
    let sources = config
        .sources
        .iter()
        .map(|source| SourceRoot { name: source.name.clone(), path: source.path.display().to_string() })
        .collect();
    let manifest = Manifest::new(config.host.clone(), SnapshotId::at(options.now), sources, files, deleted);

    let changed = match &previous {
        Some(previous) => previous.files != manifest.files || previous.deleted != manifest.deleted,
        None => !manifest.files.is_empty(),
    };
    if changed {
        report.snapshot = Some(write(repo, manifest)?);
    } else if let Some(previous) = &previous {
        repo.repair_inventory(previous)?;
    }
    Ok(report)
}

/// A snapshot must never name a file that is not on the share, so what this run wrote is looked at
/// again just before publishing. One stat per new file; unchanged files cost nothing.
fn confirm_visible(repo: &Repo, written: &[(StoredFile, u64)]) -> Result<()> {
    let Some((file, _)) = written.iter().find(|(file, size)| !repo.has(file, *size)) else { return Ok(()) };
    let path = repo.path_of(file);
    bail!(Failure::new(
        Code::Repository,
        format!("{} is not on the share although it was just written, so no snapshot was written", path.display()),
        "Check the NAS connection, then run the backup again.",
    ))
}

/// The snapshot goes first: a run that stops in between leaves a valid snapshot and an old
/// inventory, which the next run corrects.
fn write(repo: &Repo, mut manifest: Manifest) -> Result<SnapshotId> {
    while repo.has_snapshot(&manifest.host, manifest.id)? {
        thread::sleep(Duration::from_secs(1));
        manifest.id = manifest.id.next();
    }
    repo.save_snapshot(&manifest)?;
    repo.save_inventory(&manifest)?;
    Ok(manifest.id)
}

fn source_path(session: &Session, transfer: &Transfer) -> Result<PathBuf> {
    let source = Source::find(&session.config.sources, &transfer.key.source)
        .with_context(|| format!("source {} is not in the config", transfer.key.source))?;
    Ok(source.path.join(transfer.key.path.as_str()))
}

enum Failed {
    /// Only this file is affected: warn and keep its previous entry.
    Skip(String),
    Stop(anyhow::Error),
}

/// Makes sure the file's content is in the repository. Returns its hash and whether it was copied.
fn store(repo: &Repo, session: &Session, path: &Path, transfer: &Transfer) -> Result<(ContentHash, bool), Failed> {
    let attempt = || store_once(repo, session, path, transfer);
    // A dropped connection often comes back, so a failed write gets a second try.
    let result = attempt().or_else(|error| match error {
        CopyError::Destination(_) => attempt(),
        other => Err(other),
    });
    let key = &transfer.key;
    result.map_err(|error| match error {
        CopyError::Source(error) => Failed::Skip(format!("cannot read {key}, keeping its last backup: {error}")),
        CopyError::Changed => Failed::Skip(format!("{key} changed while it was read, keeping its last backup")),
        CopyError::Destination(error) if concerns_one_file(error.kind()) => {
            Failed::Skip(format!("cannot store {key} on the share, keeping its last backup: {error}"))
        }
        CopyError::Destination(error) => Failed::Stop(
            Failure::new(
                Code::Repository,
                format!("cannot write to the repository: {error}"),
                "Check the NAS connection and its free space, then run the backup again.",
            )
            .into(),
        ),
    })
}

fn concerns_one_file(kind: ErrorKind) -> bool {
    use ErrorKind::{DirectoryNotEmpty, InvalidFilename, InvalidInput, IsADirectory, NotADirectory};
    matches!(kind, DirectoryNotEmpty | InvalidFilename | InvalidInput | IsADirectory | NotADirectory)
}

fn store_once(
    repo: &Repo,
    session: &Session,
    path: &Path,
    transfer: &Transfer,
) -> Result<(ContentHash, bool), CopyError> {
    let scanned = &transfer.scanned;
    let unchanged = || fs::metadata(path).is_ok_and(|m| m.len() == scanned.size && mtime_nanos(&m) == scanned.mtime);
    let complete = |copied: &Copied| copied.size == scanned.size && unchanged();
    let read = |count| session.progress.bytes(Stage::Reading, count);
    let copying = |count| session.progress.bytes(Stage::Copying, count);
    match transfer.store {
        Store::Object => {
            let hash = hash_file(path, read).map_err(CopyError::Source)?;
            if repo.has(&StoredFile::Object(hash), scanned.size) {
                return if unchanged() { Ok((hash, false)) } else { Err(CopyError::Changed) };
            }
            repo.put_object(path, hash, scanned.mtime, &copying, complete)?;
            Ok((hash, true))
        }
        Store::Current => {
            let file = StoredFile::Current(session.config.host.clone(), transfer.key.clone());
            // Spare the upload of a large file whose copy on the share already has this content.
            if let Some(before) = &transfer.previous
                && before.store == Store::Current
                && before.size == scanned.size
                && repo.holds_current(&file, before.size, before.mtime)
                && hash_file(path, read).map_err(CopyError::Source)? == before.hash
                && unchanged()
            {
                repo.set_mtime(&file, scanned.mtime);
                return Ok((before.hash, false));
            }
            Ok((repo.put(path, &file, scanned.mtime, &copying, complete)?.hash, true))
        }
    }
}
