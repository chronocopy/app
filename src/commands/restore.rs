//! `restore`: copy files as they were into a folder of the user's choice, never over the originals.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, bail};
use schemars::JsonSchema;
use serde::Serialize;

use super::{
    FileInfo, history,
    progress::{Event, Outcome, Stage},
    report,
    session::Session,
};
use crate::{
    domain::{
        attributes::{Attributes, Value},
        dates::DateSpec,
        failure::{Code, Failure},
        manifest::{self, FileEntry, FolderEntry, Manifest},
        pattern::Selector,
        refs::StoredFile,
        types::{FileKey, SnapshotId, Store},
    },
    infra::files::{CopyError, copy_atomic, link_atomic, set_attributes, set_folder_attributes},
};

#[derive(Debug)]
pub struct Options {
    pub date: Option<DateSpec>,
    pub version: Option<usize>,
    pub deleted: bool,
    pub to: PathBuf,
    pub selector: Selector,
    pub overwrite: bool,
    pub dry_run: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RestoreReport {
    pub dry_run: bool,
    pub snapshot: Option<SnapshotId>,
    pub to: String,
    /// Restored, or for a dry run what would be.
    pub files: Vec<FileInfo>,
    /// Empty folders and folders with extended attributes, likewise.
    pub folders: Vec<FileKey>,
    pub bytes: u64,
    /// Large files, of which only the latest copy exists, whatever date was asked for.
    pub latest_copy_only: Vec<FileKey>,
    pub warnings: Vec<String>,
}

report!(RestoreReport => "chronocopy.restore/1");

/// The folders `restore` must stay out of, identified by device and inode so that
/// other spellings and symlinks cannot get around the check.
struct Protected(Vec<(u64, u64, String)>);

impl Protected {
    fn new(session: &Session) -> Self {
        let sources = session.config.sources.iter().map(|s| (s.path.as_path(), format!("source {}", s.name)));
        let repository = [(session.repo.root(), "the repository".to_string())];
        let identify = |(path, name): (&Path, String)| fs::metadata(path).ok().map(|m| (m.dev(), m.ino(), name));
        Self(sources.chain(repository).filter_map(identify).collect())
    }

    fn check(&self, folder: &Path) -> Result<()> {
        let Ok(metadata) = fs::metadata(folder) else { return Ok(()) };
        match self.0.iter().find(|(dev, ino, _)| (*dev, *ino) == (metadata.dev(), metadata.ino())) {
            Some((_, _, name)) => bail!(Failure::new(
                Code::Usage,
                format!("{} is {name}", folder.display()),
                "Choose a --to folder outside the backed-up folders.",
            )),
            None => Ok(()),
        }
    }
}

/// The absolute, symlink-free form of `--to`, which need not exist yet.
fn target_folder(to: &Path, protected: &Protected) -> Result<PathBuf> {
    let absolute = std::path::absolute(to).context("invalid --to folder")?;
    if absolute.components().any(|part| part == Component::ParentDir) {
        bail!(Failure::new(Code::Usage, "--to must not contain `..`", "Give the folder directly."));
    }
    let existing = absolute.ancestors().find(|path| path.exists()).unwrap_or(&absolute);
    let resolved = fs::canonicalize(existing)?.join(absolute.strip_prefix(existing)?);
    resolved.ancestors().try_for_each(|folder| protected.check(folder))?;
    Ok(resolved)
}

/// What is to be made at the end of a path below `--to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    File,
    Folder,
    Link,
}

/// Creates the folders for `key` below `to`, one level at a time, and returns its path. A `Folder` is
/// created too. `Ok(None)` means that something is in the way, which every symlink above the end is.
fn destination(to: &Path, key: &FileKey, leaf: Leaf, protected: &Protected, create: bool) -> Result<Option<PathBuf>> {
    let mut path = to.to_path_buf();
    let mut parts = std::iter::once(key.source.as_str()).chain(key.path.as_str().split('/')).peekable();
    while let Some(part) = parts.next() {
        path.push(OsStr::new(part));
        let wanted = if parts.peek().is_none() { leaf } else { Leaf::Folder };
        match fs::symlink_metadata(&path) {
            // What `symlink_metadata` calls a folder is never a link.
            Ok(metadata) => {
                let fits = match wanted {
                    Leaf::File => !metadata.is_dir() && !metadata.is_symlink(),
                    Leaf::Folder => metadata.is_dir(),
                    Leaf::Link => !metadata.is_dir(),
                };
                if !fits {
                    return Ok(None);
                }
            }
            Err(_) if create && wanted == Leaf::Folder => {
                fs::create_dir(&path).with_context(|| format!("cannot create {}", path.display()))?;
            }
            Err(_) => {}
        }
        if wanted == Leaf::Folder {
            protected.check(&path)?;
        }
    }
    Ok(Some(path))
}

struct Selection {
    snapshot: Option<SnapshotId>,
    files: Vec<FileEntry>,
    folders: Vec<FolderEntry>,
    warnings: Vec<String>,
}

/// The files to restore. `--version` has to read every snapshot, which is then handed back for reuse.
fn select(session: &Session, options: &Options) -> Result<(Selection, Option<Vec<Manifest>>)> {
    if let Some(back) = options.version {
        let manifests = session.repo.manifests(&session.config.host, session.config.jobs)?;
        let picks = history::pick_versions(&manifests, &options.selector, back);
        if picks.found.is_empty() && !picks.current_only.is_empty() {
            let message = picks.warnings(back).join("; ");
            bail!(Failure::new(Code::NotFound, message, "Restore ~0, the newest copy."));
        }
        let unmatched = options.selector.unmatched(manifest::keys(&manifests));
        let warnings = unmatched.into_iter().chain(picks.warnings(back)).collect();
        let files = picks.found.iter().map(|version| version.entry.clone()).collect();
        return Ok((Selection { snapshot: None, files, folders: vec![], warnings }, Some(manifests)));
    }
    if options.date.is_none() && !options.deleted {
        bail!(Failure::new(Code::Usage, "nothing says which state to restore", "Pass --date, --version or --deleted."));
    }
    let manifest = history::resolve(session, options.date.as_ref())?;
    let (picked, warnings) = history::select(&manifest, &options.selector, options.deleted);
    let files = picked.into_iter().map(|(entry, _)| entry.clone()).collect();
    let folders = manifest
        .folders
        .iter()
        .filter(|folder| !options.deleted && options.selector.selects(&folder.key))
        .cloned()
        .collect();
    Ok((Selection { snapshot: Some(manifest.id), files, folders, warnings }, None))
}

/// The newest entry of each of the large files `wanted`: each has one copy, which the newest manifest naming
/// it describes. Snapshots are read from the newest back, only as far as it takes to find them all, unless
/// `loaded` has them already, oldest first.
fn latest_copies(
    session: &Session,
    mut wanted: BTreeSet<FileKey>,
    loaded: Option<Vec<Manifest>>,
) -> Result<BTreeMap<FileKey, FileEntry>> {
    let mut found = BTreeMap::new();
    let mut take = |manifests: &[Manifest], wanted: &mut BTreeSet<FileKey>| {
        for entry in manifests.iter().rev().flat_map(Manifest::stored).filter(|entry| entry.store == Store::Current) {
            if wanted.remove(&entry.key) {
                found.insert(entry.key.clone(), entry.clone());
            }
        }
    };
    if let Some(manifests) = loaded {
        take(&manifests, &mut wanted);
    } else if !wanted.is_empty() {
        let (repo, host) = (&session.repo, &session.config.host);
        let ids = repo.snapshot_ids(host)?;
        // The newest one names nearly every file, so it is read by itself.
        let (mut older, mut batch) = (ids.as_slice(), 1);
        while !wanted.is_empty() && !older.is_empty() {
            session.interrupt.check()?;
            let (rest, next) = older.split_at(older.len().saturating_sub(batch));
            take(&repo.load_all(host, next, session.config.jobs)?, &mut wanted);
            (older, batch) = (rest, session.config.jobs.get() as usize);
        }
    }
    Ok(found)
}

struct FileOutcome {
    restored: bool,
    warnings: Vec<String>,
}

impl FileOutcome {
    fn restored() -> Result<Self> {
        Ok(Self { restored: true, warnings: vec![] })
    }

    fn skipped(warning: String) -> Result<Self> {
        Ok(Self { restored: false, warnings: vec![warning] })
    }
}

/// A new name next to `path`, so that a leftover of a killed run never gets in the way.
fn temporary_beside(path: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let number = COUNTER.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".chronocopy-{}-{number}.tmp", std::process::id()))
}

/// The attributes to set, those stored as objects read and checked. What cannot be read is left out.
fn values(
    session: &Session,
    key: &FileKey,
    attributes: &Attributes,
    warnings: &mut Vec<String>,
) -> Vec<(String, Vec<u8>)> {
    attributes
        .iter()
        .filter_map(|(name, value)| {
            let bytes = match value {
                Value::Inline(bytes) => Ok(bytes.as_slice().to_vec()),
                Value::Object { hash, size } => session.repo.read_object(*hash, *size),
            };
            bytes
                .map_err(|error| warnings.push(format!("{key}: cannot read the attribute {name}: {error}")))
                .ok()
                .map(|bytes| (name.to_string(), bytes))
        })
        .collect()
}

/// Copies one file below `to`, unless something there or in the repository speaks against it.
fn restore_file(
    session: &Session,
    options: &Options,
    entry: &FileEntry,
    to: &Path,
    protected: &Protected,
) -> Result<FileOutcome> {
    let key = &entry.key;
    let Some(path) = destination(to, key, Leaf::File, protected, !options.dry_run)? else {
        return FileOutcome::skipped(format!("skipped {key}: a symlink, file or folder is in the way"));
    };
    if !options.overwrite && path.symlink_metadata().is_ok() {
        return FileOutcome::skipped(format!("skipped {key}: it already exists, use --overwrite to replace it"));
    }
    if options.dry_run {
        return FileOutcome::restored();
    }
    let Some(content) = StoredFile::content(&session.config.host, entry) else {
        return FileOutcome::skipped(format!("skipped {key}: its snapshot holds no content for it"));
    };
    let stored = session.repo.path_of(&content);
    let temporary = temporary_beside(&path);
    let copying = |count| session.progress.bytes(0, Stage::Copying, count);
    let mut warnings = Vec::new();
    let attributes = values(session, key, &entry.attributes, &mut warnings);
    let mut refused = Vec::new();
    let mut newer = false;
    let result = copy_atomic(&stored, &temporary, &path, entry.mtime, entry.mode, &copying, |copied, file| {
        newer = copied.hash != entry.hash;
        // An object is named by its content, so anything else is damage.
        let wanted = !newer || entry.store == Store::Current;
        if wanted {
            refused = set_attributes(file, &attributes);
        }
        wanted
    });
    match result {
        Ok(_) => {
            warnings.extend(newer.then(|| format!("{key}: the copy is newer than the last snapshot")));
            warnings.extend(refused.into_iter().map(|problem| format!("{key}: {problem}")));
            Ok(FileOutcome { restored: true, warnings })
        }
        Err(CopyError::Changed) => {
            FileOutcome::skipped(format!("skipped {key}: its stored copy is damaged, run `chronocopy check`"))
        }
        Err(CopyError::Source(error)) => {
            FileOutcome::skipped(format!("skipped {key}: cannot read it from the repository: {error}"))
        }
        Err(CopyError::Destination(error)) => Err(Failure::new(
            Code::Error,
            format!("cannot write {}: {error}", path.display()),
            "Check free space and permissions of the --to folder.",
        )
        .into()),
    }
}

/// Makes the link that `entry` records at its place below `to`.
fn restore_link(options: &Options, entry: &FileEntry, to: &Path, protected: &Protected) -> Result<FileOutcome> {
    let key = &entry.key;
    let Some(target) = entry.link.as_deref() else {
        return FileOutcome::skipped(format!("skipped {key}: its snapshot does not say where it points"));
    };
    let Some(path) = destination(to, key, Leaf::Link, protected, !options.dry_run)? else {
        return FileOutcome::skipped(format!("skipped {key}: a symlink, file or folder is in the way"));
    };
    if fs::read_link(&path).is_ok_and(|there| there.as_os_str() == target) {
        return FileOutcome::restored();
    }
    if !options.overwrite && path.symlink_metadata().is_ok() {
        return FileOutcome::skipped(format!("skipped {key}: it already exists, use --overwrite to replace it"));
    }
    if options.dry_run {
        return FileOutcome::restored();
    }
    match link_atomic(target, &temporary_beside(&path), &path) {
        Ok(()) => FileOutcome::restored(),
        Err(error) => FileOutcome::skipped(format!("skipped {key}: cannot make the link: {error}")),
    }
}

/// Makes an empty folder, or gives one its attributes.
fn restore_folder(
    session: &Session,
    options: &Options,
    folder: &FolderEntry,
    to: &Path,
    protected: &Protected,
) -> Result<FileOutcome> {
    let key = &folder.key;
    let Some(path) = destination(to, key, Leaf::Folder, protected, !options.dry_run)? else {
        return FileOutcome::skipped(format!("skipped {key}: a symlink or file is in the way"));
    };
    if options.dry_run {
        return FileOutcome::restored();
    }
    let mut warnings = Vec::new();
    let attributes = values(session, key, &folder.attributes, &mut warnings);
    let refused = set_folder_attributes(&path, &attributes, !options.overwrite);
    warnings.extend(refused.into_iter().map(|problem| format!("{key}: {problem}")));
    Ok(FileOutcome { restored: true, warnings })
}

pub fn run(session: &Session, options: &Options) -> Result<RestoreReport> {
    let protected = Protected::new(session);
    let to = target_folder(&options.to, &protected)?;
    let (Selection { snapshot, files, folders, mut warnings }, loaded) = select(session, options)?;

    // Only large files need a look at other snapshots than the one asked for.
    let large = files.iter().filter(|entry| entry.store == Store::Current).map(|entry| entry.key.clone()).collect();
    let mut latest = latest_copies(session, large, loaded)?;

    if files.is_empty() && folders.is_empty() && warnings.is_empty() {
        warnings.push("no file matches".into());
    }

    let mut files = files;
    let mut latest_copy_only = Vec::new();
    for entry in &mut files {
        if entry.store == Store::Current
            && let Some(newest) = latest.remove(&entry.key)
        {
            *entry = newest;
            latest_copy_only.push(entry.key.clone());
        }
    }
    if !options.dry_run {
        fs::create_dir_all(&to).with_context(|| format!("cannot create {}", to.display()))?;
        let bytes = files.iter().map(|entry| entry.size).sum();
        session.progress.emit(Event::Start { files: files.len() as u64, bytes });
    }

    // Links come last, so that nothing is ever written through one.
    let (links, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|entry| entry.store == Store::Link);
    let mut restored = Vec::new();
    let mut restored_folders = Vec::new();
    let mut restore = |entry: FileEntry, warnings: &mut Vec<String>| -> Result<()> {
        session.interrupt.check()?;
        if !options.dry_run {
            session.progress.emit(Event::File { id: 0, name: &entry.key.to_string(), size: entry.size });
        }
        let outcome = match entry.store {
            Store::Link => restore_link(options, &entry, &to, &protected)?,
            _ => restore_file(session, options, &entry, &to, &protected)?,
        };
        if !options.dry_run {
            let done = if outcome.restored { Outcome::Done } else { Outcome::Skipped };
            session.progress.emit(Event::FileDone(0, done));
        }
        warnings.extend(outcome.warnings);
        if outcome.restored {
            restored.push(FileInfo::from(&entry));
        }
        Ok(())
    };
    files.into_iter().try_for_each(|entry| restore(entry, &mut warnings))?;
    for folder in folders {
        session.interrupt.check()?;
        let outcome = restore_folder(session, options, &folder, &to, &protected)?;
        warnings.extend(outcome.warnings);
        if outcome.restored {
            restored_folders.push(folder.key);
        }
    }
    links.into_iter().try_for_each(|entry| restore(entry, &mut warnings))?;

    Ok(RestoreReport {
        dry_run: options.dry_run,
        snapshot,
        to: to.display().to_string(),
        bytes: restored.iter().map(|file| file.size).sum(),
        files: restored,
        folders: restored_folders,
        latest_copy_only,
        warnings,
    })
}
