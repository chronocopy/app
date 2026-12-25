//! `restore`: copy files as they were into a folder of the user's choice, never over the originals.

use std::{
    collections::BTreeMap,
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
        dates::DateSpec,
        failure::{Code, Failure},
        manifest::{FileEntry, Manifest},
        pattern::Selector,
        refs::StoredFile,
        types::{FileKey, SnapshotId, Store},
    },
    infra::files::{CopyError, copy_atomic},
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

/// Creates the folder for `key` below `to`, one level at a time, and returns the file's path.
/// `Ok(None)` means a symlink or a file is in the way.
fn destination(to: &Path, key: &FileKey, protected: &Protected, create: bool) -> Result<Option<PathBuf>> {
    let mut path = to.to_path_buf();
    let mut parts = std::iter::once(key.source.as_str()).chain(key.path.as_str().split('/')).peekable();
    while let Some(part) = parts.next() {
        path.push(OsStr::new(part));
        let is_file = parts.peek().is_none();
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() || metadata.is_dir() == is_file => return Ok(None),
            Ok(_) => {}
            Err(_) if create && !is_file => {
                fs::create_dir(&path).with_context(|| format!("cannot create {}", path.display()))?;
            }
            Err(_) => {}
        }
        if !is_file {
            protected.check(&path)?;
        }
    }
    Ok(Some(path))
}

struct Selection {
    snapshot: Option<SnapshotId>,
    files: Vec<FileEntry>,
    warnings: Vec<String>,
}

/// The files to restore. `--version` has to read every snapshot, which is then handed back for reuse.
fn select(session: &Session, options: &Options) -> Result<(Selection, Option<Vec<Manifest>>)> {
    if let Some(back) = options.version {
        let manifests = session.repo.manifests(&session.config.host)?;
        let picks = history::pick_versions(&manifests, &options.selector, back);
        if picks.found.is_empty() && !picks.current_only.is_empty() {
            let message = picks.warnings(back).join("; ");
            bail!(Failure::new(Code::NotFound, message, "Restore ~0, the newest copy."));
        }
        let keys = manifests.iter().flat_map(|m| &m.files).map(|entry| &entry.key);
        let warnings = options.selector.unmatched(keys).into_iter().chain(picks.warnings(back)).collect();
        let files = picks.found.into_iter().map(|version| version.entry).collect();
        return Ok((Selection { snapshot: None, files, warnings }, Some(manifests)));
    }
    if options.date.is_none() && !options.deleted {
        bail!(Failure::new(Code::Usage, "nothing says which state to restore", "Pass --date, --version or --deleted."));
    }
    let manifest = history::resolve(session, options.date.as_ref())?;
    let wanted = |entry: &&FileEntry| options.selector.selects(&entry.key);
    let (files, warnings) = if options.deleted {
        let files = manifest.deleted.iter().map(|t| &t.file).filter(wanted).cloned().collect();
        (files, options.selector.unmatched(manifest.deleted.iter().map(|t| &t.file.key)))
    } else {
        let files = manifest.files.iter().filter(wanted).cloned().collect();
        (files, options.selector.unmatched(manifest.files.iter().map(|entry| &entry.key)))
    };
    Ok((Selection { snapshot: Some(manifest.id), files, warnings }, None))
}

struct FileOutcome {
    restored: bool,
    warning: Option<String>,
}

impl FileOutcome {
    fn skipped(warning: String) -> Result<Self> {
        Ok(Self { restored: false, warning: Some(warning) })
    }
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
    let Some(path) = destination(to, key, protected, !options.dry_run)? else {
        return FileOutcome::skipped(format!("skipped {key}: a symlink, file or folder is in the way"));
    };
    if !options.overwrite && path.symlink_metadata().is_ok() {
        return FileOutcome::skipped(format!("skipped {key}: it already exists, use --overwrite to replace it"));
    }
    if options.dry_run {
        return Ok(FileOutcome { restored: true, warning: None });
    }
    let stored = session.repo.path_of(&StoredFile::of(&session.config.host, entry));
    // One name per file, so that a leftover of a killed run never gets in the way.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let number = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_file_name(format!(".chronocopy-{}-{number}.tmp", std::process::id()));
    let copying = |count| session.progress.bytes(0, Stage::Copying, count);
    let mut newer = false;
    let result = copy_atomic(&stored, &temporary, &path, entry.mtime, entry.mode, &copying, |copied| {
        newer = copied.hash != entry.hash;
        // An object is named by its content, so anything else is damage.
        !newer || entry.store == Store::Current
    });
    match result {
        Ok(_) => {
            let warning = newer.then(|| format!("{key}: the copy is newer than the last snapshot"));
            Ok(FileOutcome { restored: true, warning })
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

pub fn run(session: &Session, options: &Options) -> Result<RestoreReport> {
    let protected = Protected::new(session);
    let to = target_folder(&options.to, &protected)?;
    let (Selection { snapshot, files, mut warnings }, loaded) = select(session, options)?;

    // A large file has one copy, described by the newest manifest that names it. Only that needs
    // every snapshot, so a restore of small files by date reads the one snapshot it asked for.
    let manifests = match loaded {
        Some(manifests) => manifests,
        None if files.iter().any(|entry| entry.store == Store::Current) => {
            session.repo.manifests(&session.config.host)?
        }
        None => vec![],
    };
    let latest_copies: BTreeMap<&FileKey, &FileEntry> = manifests
        .iter()
        .flat_map(Manifest::stored)
        .filter(|entry| entry.store == Store::Current)
        .map(|entry| (&entry.key, entry))
        .collect();

    if files.is_empty() && warnings.is_empty() {
        warnings.push("no file matches".into());
    }

    let mut files = files;
    let mut latest_copy_only = Vec::new();
    for entry in &mut files {
        if entry.store == Store::Current
            && let Some(&latest) = latest_copies.get(&entry.key)
        {
            *entry = latest.clone();
            latest_copy_only.push(entry.key.clone());
        }
    }
    if !options.dry_run {
        fs::create_dir_all(&to).with_context(|| format!("cannot create {}", to.display()))?;
        let bytes = files.iter().map(|entry| entry.size).sum();
        session.progress.emit(Event::Start { files: files.len() as u64, bytes });
    }

    let mut restored = Vec::new();
    for entry in files {
        session.interrupt.check()?;
        if !options.dry_run {
            session.progress.emit(Event::File { id: 0, name: &entry.key.to_string(), size: entry.size });
        }
        let outcome = restore_file(session, options, &entry, &to, &protected)?;
        if !options.dry_run {
            let done = if outcome.restored { Outcome::Done } else { Outcome::Skipped };
            session.progress.emit(Event::FileDone(0, done));
        }
        warnings.extend(outcome.warning);
        if outcome.restored {
            restored.push(FileInfo::from(&entry));
        }
    }

    Ok(RestoreReport {
        dry_run: options.dry_run,
        snapshot,
        to: to.display().to_string(),
        bytes: restored.iter().map(|file| file.size).sum(),
        files: restored,
        latest_copy_only,
        warnings,
    })
}
