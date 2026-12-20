//! Walking the source folders. Only metadata is read here, never content.

use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use walkdir::WalkDir;

use crate::{
    domain::{
        manifest::Manifest,
        pattern::{self, Ignores},
        plan::{Absence, Scanned},
        types::{FileKey, RelPath, SourceName},
    },
    infra::{config::Source, repo::mtime_nanos},
};

#[derive(Debug, Default)]
pub struct Scan {
    pub files: BTreeMap<FileKey, Scanned>,
    /// Sources that could not be scanned, with the reason. Their last state is carried forward.
    pub skipped: BTreeMap<SourceName, String>,
    /// Paths below a source that could not be looked at.
    unreadable: Vec<(SourceName, String)>,
    /// The `.gitignore` files met, for the sources that obey them.
    ignores: BTreeMap<SourceName, Ignores>,
    pub warnings: Vec<String>,
}

/// `avoid` are folders that are never entered, such as the repository itself and its mount point.
pub fn scan(sources: &[Source], previous: Option<&Manifest>, avoid: &[&Path]) -> Scan {
    // Canonical, so that a folder is avoided however it is reached.
    let avoid: Vec<PathBuf> = avoid.iter().map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.into())).collect();
    let mut scan = Scan::default();
    for source in sources {
        let had_files = previous.is_some_and(|m| m.files.iter().any(|f| f.key.source == source.name));
        match fs::read_dir(&source.path).map(|mut entries| entries.next().is_none()) {
            Ok(true) if had_files => scan.skip(source, "is empty, but it had files at the last backup"),
            Ok(_) => scan.walk(source, &avoid),
            Err(error) => scan.skip(source, &format!("cannot be read: {error}")),
        }
    }
    scan
}

/// Reads the `.gitignore` in `folder`, a path below `root`. One that is a symlink is not followed.
fn load_ignore(ignores: &mut Ignores, root: &Path, folder: &str, warnings: &mut Vec<String>) {
    let file = root.join(folder).join(".gitignore");
    if !fs::symlink_metadata(&file).is_ok_and(|metadata| metadata.is_file()) {
        return;
    }
    match fs::read(&file) {
        Ok(bytes) => {
            let errors = ignores.add(folder, &String::from_utf8_lossy(&bytes));
            warnings.extend(errors.into_iter().map(|error| format!("{}: {error}; line not applied", file.display())));
        }
        Err(error) => warnings.push(format!("cannot read {}, so it ignores nothing: {error}", file.display())),
    }
}

/// Whether the next backup takes the file at `path` in `source`, going by what is on disk now.
pub fn would_back_up(source: &Source, path: &str) -> bool {
    let mut ignores = Ignores::default();
    if source.rules.reads_gitignore() {
        for folder in [""].into_iter().chain(pattern::parents(path)) {
            // Warnings are for the scan to give.
            load_ignore(&mut ignores, &source.path, folder, &mut Vec::new());
        }
    }
    source.rules.selects(path, &ignores)
        && fs::symlink_metadata(source.path.join(path)).is_ok_and(|metadata| metadata.is_file())
}

impl Scan {
    fn skip(&mut self, source: &Source, reason: &str) {
        let reason = format!("{} {reason}", source.path.display());
        self.warnings.push(format!("source {} skipped, its last backup is kept: {reason}", source.name));
        self.skipped.insert(source.name.clone(), reason);
    }

    fn walk(&mut self, source: &Source, avoid: &[PathBuf]) {
        // Canonical, so that `avoid` matches even when the source is reached through a symlink.
        let root = fs::canonicalize(&source.path).unwrap_or_else(|_| source.path.clone());
        let relative = |path: &Path| path.strip_prefix(&root).ok().and_then(Path::to_str).map(String::from);
        let obeys = source.rules.reads_gitignore();
        let mut ignores = Ignores::default();
        if obeys {
            load_ignore(&mut ignores, &root, "", &mut self.warnings);
        }
        let mut entries = WalkDir::new(&root).min_depth(1).into_iter();
        while let Some(entry) = entries.next() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.warnings.push(format!("unreadable, keeping its last backup: {error}"));
                    match error.path().and_then(&relative).filter(|path| !path.is_empty()) {
                        Some(path) => self.unreadable.push((source.name.clone(), path)),
                        None => self.skip(source, "could not be listed completely"),
                    }
                    continue;
                }
            };
            if entry.file_type().is_dir() {
                let path = relative(entry.path());
                if avoid.iter().any(|folder| folder == entry.path())
                    || path.as_deref().is_some_and(|path| source.rules.prunes(path, &ignores))
                {
                    entries.skip_current_dir();
                } else if let Some(path) = path.filter(|_| obeys) {
                    load_ignore(&mut ignores, &root, &path, &mut self.warnings);
                }
                continue;
            }
            // Symlinks and special files are not backed up.
            if !entry.file_type().is_file() {
                continue;
            }
            let Some(path) = relative(entry.path()) else {
                self.warnings.push(format!("skipped, name is not UTF-8: {}", entry.path().display()));
                continue;
            };
            if !source.rules.selects(&path, &ignores) {
                continue;
            }
            let key = RelPath::parse(&path).map(|path| FileKey::new(source.name.clone(), path));
            match (key, fs::symlink_metadata(entry.path())) {
                (Ok(key), Ok(metadata)) => {
                    let mode = metadata.permissions().mode().into();
                    let scanned = Scanned { size: metadata.len(), mtime: mtime_nanos(&metadata), mode };
                    self.files.insert(key, scanned);
                }
                (Ok(key), Err(error)) => {
                    self.warnings.push(format!("unreadable, keeping its last backup: {error}"));
                    self.unreadable.push((key.source, path));
                }
                (Err(error), _) => self.warnings.push(format!("skipped: {error}")),
            }
        }
        self.ignores.insert(source.name.clone(), ignores);
    }

    /// Why `key`, known from the last backup, was not found. Its source must be configured.
    pub fn absence(&self, sources: &[Source], key: &FileKey) -> Absence {
        let Some(source) = sources.iter().find(|s| s.name == key.source) else { return Absence::Excluded };
        let path = key.path.as_str();
        let hidden = self.skipped.contains_key(&key.source)
            || self.unreadable.iter().any(|(name, folder)| {
                *name == key.source
                    && path.strip_prefix(folder.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            });
        if hidden {
            return Absence::Unreadable;
        }
        // Loaded by the walk. Folders it did not enter are ruled out by their own parent's file.
        let none = Ignores::default();
        let ignores = self.ignores.get(&key.source).unwrap_or(&none);
        match fs::symlink_metadata(source.path.join(path)) {
            // Selected but not found under this name: renamed in case only.
            Ok(metadata) if metadata.is_file() && source.rules.selects(path, ignores) => Absence::Deleted,
            Ok(metadata) if metadata.is_dir() => Absence::Deleted,
            Ok(_) => Absence::Excluded,
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Absence::Deleted,
            Err(_) => Absence::Unreadable,
        }
    }
}
