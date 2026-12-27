//! `backup` and `diff`: the same comparison, with or without copying.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    fs,
    io::{self, ErrorKind},
    path::Path,
    sync::{
        Condvar, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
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
        attributes::{Attributes, Value},
        failure::{Code, Failure},
        manifest::{FileEntry, FolderEntry, Manifest, SourceRoot, Tombstone},
        plan::{Change, Content, Plan, Scanned, Transfer},
        refs::{self, StoredFile},
        types::{ContentHash, FileKey, HostName, RelPath, SnapshotId, SourceName, Store},
    },
    infra::{
        config::Source,
        files::{Copied, CopyError, hash_file, mtime_nanos, read_attribute},
        interrupt::Interrupt,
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
    /// Same content, other extended attributes, such as Finder tags.
    pub attributes_changed: Vec<FileChange>,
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
                attributes_changed: vec![],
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
            // A link has nothing to copy.
            Store::Link => {}
        }
    }

    fn permissions(&mut self, entry: &FileEntry) {
        self.source(&entry.key.source).permissions_changed.push(FileChange::from(entry));
    }

    fn attributes(&mut self, entry: &FileEntry) {
        self.source(&entry.key.source).attributes_changed.push(FileChange::from(entry));
    }

    /// What can be told from the plan alone, without reading any file.
    fn planned(&mut self, plan: &Plan) {
        plan.permissions.iter().for_each(|entry| self.permissions(entry));
        plan.attributes.iter().for_each(|entry| self.attributes(entry));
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
    let latest = repo.latest(&config.host)?;
    let inventory_behind = latest.as_ref().is_some_and(|latest| latest.inventory_behind);
    let previous = latest.map(|latest| latest.manifest);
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
    let results = store_all(session, &plan.transfers);
    for (transfer, stored) in plan.transfers.into_iter().zip(results) {
        // Files are taken in order, so an error that ends the run comes before any file it left out.
        let Some(stored) = stored else {
            session.interrupt.check()?;
            bail!("{} was never stored, so no snapshot was written", transfer.key);
        };
        match stored {
            Ok((hash, copied)) => {
                let entry = entry_of(&transfer, hash);
                // A file that was only touched is recorded, but is not a change worth reporting.
                match transfer.previous.as_ref() {
                    Some(before) if before.hash == hash && before.store == transfer.store => {
                        if transfer.change != Change::Verify {
                            if entry.mode.is_some_and(|mode| before.permissions_differ(mode)) {
                                report.permissions(&entry);
                            }
                            if before.attributes != entry.attributes {
                                report.attributes(&entry);
                            }
                        }
                    }
                    _ => report.changed(&transfer),
                }
                if copied {
                    report.copied(transfer.store, entry.size);
                    written.extend(StoredFile::content(&config.host, &entry).map(|file| (file, entry.size)));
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
    let mut folders = plan.folders;
    store_attributes(session, &mut files, &mut folders, previous.as_ref(), &mut report.warnings, &mut written)?;
    session.interrupt.check()?;
    confirm_visible(repo, &written)?;

    let mut deleted = plan.tombstones;
    deleted.extend(plan.deleted.into_iter().map(|file| Tombstone { file, deleted_at: options.now }));
    let sources = config
        .sources
        .iter()
        .map(|source| SourceRoot { name: source.name.clone(), path: source.path.display().to_string() })
        .collect();
    let manifest =
        Manifest::new(config.host.clone(), SnapshotId::at(options.now), sources, files, deleted).with_folders(folders);

    let changed = match &previous {
        Some(previous) => {
            previous.files != manifest.files
                || previous.deleted != manifest.deleted
                || previous.folders != manifest.folders
        }
        None => !manifest.files.is_empty() || !manifest.folders.is_empty(),
    };
    if changed {
        report.snapshot = Some(write(repo, manifest)?);
    } else if let Some(previous) = &previous
        && inventory_behind
    {
        repo.save_inventory(previous)?;
    }
    Ok(report)
}

/// What the snapshot records for a file that has just been stored.
fn entry_of(transfer: &Transfer, hash: ContentHash) -> FileEntry {
    let Scanned { size, mtime, ref content } = transfer.scanned;
    let (mode, attributes, link) = match content {
        Content::File { mode, attributes } => {
            let last = || transfer.previous.as_ref().map(|before| before.attributes.clone());
            (Some(*mode), attributes.clone().or_else(last).unwrap_or_default(), None)
        }
        Content::Link { target } => (None, Attributes::default(), Some(target.clone())),
    };
    FileEntry { key: transfer.key.clone(), size, mtime, mode, hash, store: transfer.store, attributes, link }
}

/// Stores the large attribute values that this run's entries name and the last manifest did not. One that
/// cannot be read any more is taken out again, in favour of the last value if there was one.
fn store_attributes(
    session: &Session,
    files: &mut [FileEntry],
    folders: &mut [FolderEntry],
    previous: Option<&Manifest>,
    warnings: &mut Vec<String>,
    written: &mut Vec<(StoredFile, u64)>,
) -> Result<()> {
    let Session { repo, config, .. } = session;
    // What the last manifest names is on the share already.
    let mut known: HashSet<ContentHash> = previous
        .into_iter()
        .flat_map(refs::of_manifest)
        .filter_map(|(_, file, _)| match file {
            StoredFile::Object(hash) => Some(hash),
            StoredFile::Current(..) => None,
        })
        .collect();
    let before: BTreeMap<&FileKey, &Attributes> = previous
        .into_iter()
        .flat_map(|manifest| {
            let files = manifest.files.iter().map(|file| (&file.key, &file.attributes));
            files.chain(manifest.folders.iter().map(|folder| (&folder.key, &folder.attributes)))
        })
        .collect();
    let files = files.iter_mut().map(|file| (&file.key, &mut file.attributes));
    let folders = folders.iter_mut().map(|folder| (&folder.key, &mut folder.attributes));
    for (key, attributes) in files.chain(folders) {
        let missing: Vec<_> = attributes
            .iter()
            .filter_map(|(name, value)| match value {
                Value::Object { hash, size } if !known.contains(hash) => Some((name.to_string(), *hash, *size)),
                _ => None,
            })
            .collect();
        for (name, hash, size) in missing {
            session.interrupt.check()?;
            let file = StoredFile::Object(hash);
            if !repo.has(&file, size) {
                let Some(source) = Source::find(&config.sources, &key.source) else { continue };
                let value = read_attribute(&source.path.join(key.path.as_str()), &name);
                let Some(bytes) = value.ok().flatten().filter(|bytes| ContentHash::from(blake3::hash(bytes)) == hash)
                else {
                    warnings.push(format!("the attribute {name} of {key} changed or cannot be read, keeping the last"));
                    attributes.set(&name, before.get(key).and_then(|last| last.get(&name)).cloned());
                    continue;
                };
                repo.put_bytes(hash, &bytes)
                    .or_else(|_| repo.put_bytes(hash, &bytes))
                    .map_err(|error| cannot_write(&error, "run the backup again"))?;
                written.push((file, size));
            }
            known.insert(hash);
        }
    }
    Ok(())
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
    repo.publish(&manifest)?;
    Ok(manifest.id)
}

enum Failed {
    /// Only this file is affected: warn and keep its previous entry.
    Skip(String),
    Stop(anyhow::Error),
}

type Stored = Result<(ContentHash, bool), Failed>;

/// What the storing of one file tells the thread that reports progress.
enum Message {
    Started(usize),
    Bytes(usize, Stage, u64),
    Done(usize, Stored),
}

/// Stores the files, as many at a time as the config says. One result per transfer, `None` for a file that
/// was never started. Only the calling thread reports progress.
fn store_all(session: &Session, transfers: &[Transfer]) -> Vec<Option<Stored>> {
    let copier = Copier {
        repo: &session.repo,
        host: &session.config.host,
        sources: &session.config.sources,
        interrupt: &session.interrupt,
        claims: Claims::default(),
        next: AtomicUsize::new(0),
        failed: AtomicBool::new(false),
    };
    let results = RefCell::new(transfers.iter().map(|_| None).collect::<Vec<_>>());
    // A file's place in the plan is its id.
    let show = |message| match message {
        Message::Started(id) => {
            let transfer: &Transfer = &transfers[id];
            session.progress.emit(Event::File { id, name: &transfer.key.to_string(), size: transfer.scanned.size });
        }
        Message::Bytes(id, stage, count) => session.progress.bytes(id, stage, count),
        Message::Done(id, stored) => {
            let outcome = match &stored {
                Ok((_, true)) => Outcome::Done,
                Ok((_, false)) => Outcome::AlreadyStored,
                Err(_) => Outcome::Skipped,
            };
            session.progress.emit(Event::FileDone(id, outcome));
            results.borrow_mut()[id] = Some(stored);
        }
    };

    let jobs = (session.config.jobs.get() as usize).min(transfers.len());
    if jobs <= 1 {
        copier.work(transfers, &show);
    } else {
        thread::scope(|scope| {
            let (sender, receiver) = mpsc::channel();
            for _ in 0..jobs {
                let (sender, copier) = (sender.clone(), &copier);
                // The receiver outlives the workers, so sending cannot fail.
                scope.spawn(move || copier.work(transfers, &|message| drop(sender.send(message))));
            }
            drop(sender);
            receiver.into_iter().for_each(&show);
        });
    }
    results.into_inner()
}

/// What storing files needs. Unlike `Session`, it can be shared between threads.
struct Copier<'a> {
    repo: &'a Repo,
    host: &'a HostName,
    sources: &'a [Source],
    interrupt: &'a Interrupt,
    claims: Claims,
    /// The index of the next file to take.
    next: AtomicUsize,
    /// Raised by the first error that ends the run.
    failed: AtomicBool,
}

impl Copier<'_> {
    /// Takes one file after the other until none is left or the run is over.
    fn work(&self, transfers: &[Transfer], tell: &dyn Fn(Message)) {
        while !self.failed.load(Ordering::SeqCst) && self.interrupt.check().is_ok() {
            let index = self.next.fetch_add(1, Ordering::SeqCst);
            let Some(transfer) = transfers.get(index) else { break };
            tell(Message::Started(index));
            let stored = self.store(transfer, &|stage, count| tell(Message::Bytes(index, stage, count)));
            if matches!(stored, Err(Failed::Stop(_))) {
                self.failed.store(true, Ordering::SeqCst);
            }
            tell(Message::Done(index, stored));
        }
    }

    /// Makes sure the file's content is in the repository. Returns its hash and whether it was copied.
    fn store(&self, transfer: &Transfer, on_bytes: &dyn Fn(Stage, u64)) -> Stored {
        let key = &transfer.key;
        let source = Source::find(self.sources, &key.source)
            .with_context(|| format!("source {} is not in the config", key.source))
            .map_err(Failed::Stop)?;
        let path = source.path.join(key.path.as_str());
        retried(|| self.store_once(&path, transfer, on_bytes)).map_err(|error| match error {
            CopyError::Source(error) => Failed::Skip(format!("cannot read {key}, keeping its last backup: {error}")),
            CopyError::Changed => Failed::Skip(format!("{key} changed while it was read, keeping its last backup")),
            CopyError::Destination(error) if concerns_one_file(error.kind()) => {
                Failed::Skip(format!("cannot store {key} on the share, keeping its last backup: {error}"))
            }
            CopyError::Destination(error) => Failed::Stop(cannot_write(&error, "run the backup again")),
        })
    }

    fn store_once(
        &self,
        path: &Path,
        transfer: &Transfer,
        on_bytes: &dyn Fn(Stage, u64),
    ) -> Result<(ContentHash, bool), CopyError> {
        let repo = self.repo;
        let scanned = &transfer.scanned;
        // The target was read by the scan and is all there is to a link.
        if let Some(target) = scanned.target() {
            return Ok((blake3::hash(target.as_bytes()).into(), false));
        }
        let unchanged =
            || fs::metadata(path).is_ok_and(|m| m.len() == scanned.size && mtime_nanos(&m) == scanned.mtime);
        let complete = |copied: &Copied| copied.size == scanned.size && unchanged();
        let read = |count| on_bytes(Stage::Reading, count);
        let copying = |count| on_bytes(Stage::Copying, count);
        match transfer.store {
            // Every link has a target, so none gets here.
            Store::Link => Err(CopyError::Changed),
            Store::Object => {
                let hash = hash_file(path, read).map_err(CopyError::Source)?;
                // A twin of this file waits here, and then finds the content stored.
                let _claim = self.claims.claim(hash);
                if repo.has(&StoredFile::Object(hash), scanned.size) {
                    return if unchanged() { Ok((hash, false)) } else { Err(CopyError::Changed) };
                }
                repo.put_object(path, hash, scanned.mtime, &copying, complete)?;
                Ok((hash, true))
            }
            Store::Current => {
                let file = StoredFile::Current(self.host.clone(), transfer.key.clone());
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
}

/// The contents being stored right now, so that the same bytes are never uploaded twice at once.
#[derive(Default)]
struct Claims {
    taken: Mutex<HashSet<ContentHash>>,
    released: Condvar,
}

impl Claims {
    fn claim(&self, hash: ContentHash) -> Claim<'_> {
        let taken = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        let mut taken =
            self.released.wait_while(taken, |taken| taken.contains(&hash)).unwrap_or_else(PoisonError::into_inner);
        taken.insert(hash);
        Claim { claims: self, hash }
    }
}

struct Claim<'a> {
    claims: &'a Claims,
    hash: ContentHash,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.claims.taken.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.hash);
        self.claims.released.notify_all();
    }
}

/// A dropped connection often comes back, so a failed write gets a second try.
pub(super) fn retried<T>(attempt: impl Fn() -> Result<T, CopyError>) -> Result<T, CopyError> {
    attempt().or_else(|error| match error {
        CopyError::Destination(_) => attempt(),
        other => Err(other),
    })
}

/// A failed write that is not one file's own fault, which ends the run.
pub(super) fn cannot_write(error: &io::Error, again: &str) -> anyhow::Error {
    let hint = format!("Check the NAS connection and its free space, then {again}.");
    Failure::new(Code::Repository, format!("cannot write to the repository: {error}"), hint).into()
}

pub(super) fn concerns_one_file(kind: ErrorKind) -> bool {
    use ErrorKind::{DirectoryNotEmpty, InvalidFilename, InvalidInput, IsADirectory, NotADirectory};
    matches!(kind, DirectoryNotEmpty | InvalidFilename | InvalidInput | IsADirectory | NotADirectory)
}
