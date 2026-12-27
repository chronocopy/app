//! Walking the source folders. Only metadata is read here, never content.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use walkdir::WalkDir;

use crate::{
    domain::{
        attributes::Attributes,
        manifest::Manifest,
        pattern::{self, Ignores},
        plan::{Absence, Content, Scanned},
        types::{FileKey, RelPath, SourceName},
    },
    infra::{
        config::Source,
        files::{mtime_nanos, read_attributes},
    },
};

#[derive(Debug, Default)]
pub struct Scan {
    /// The files and symbolic links.
    pub files: BTreeMap<FileKey, Scanned>,
    /// The folders to record: those with nothing backed up below them, or with attributes.
    pub folders: BTreeMap<FileKey, Option<Attributes>>,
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
        let had_files = previous.is_some_and(|m| {
            let mut keys = m.files.iter().map(|f| &f.key).chain(m.folders.iter().map(|f| &f.key));
            keys.any(|key| key.source == source.name)
        });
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
    match fs::symlink_metadata(source.path.join(path)) {
        Ok(metadata) if metadata.is_dir() => source.rules.selects_folder(path, &ignores),
        Ok(metadata) => (metadata.is_file() || metadata.is_symlink()) && source.rules.selects(path, &ignores),
        Err(_) => false,
    }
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
        let mut folders = Vec::new();
        let mut entries = WalkDir::new(&root).min_depth(1).into_iter();
        while let Some(entry) = entries.next() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    self.warnings.push(format!("unreadable, keeping its last backup: {error}"));
                    match error.path().and_then(relative).filter(|path| !path.is_empty()) {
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
                } else if let Some(path) = path {
                    if obeys {
                        load_ignore(&mut ignores, &root, &path, &mut self.warnings);
                    }
                    if source.rules.selects_folder(&path, &ignores)
                        && let Ok(relative) = RelPath::parse(&path)
                    {
                        let attributes = self.attributes(entry.path());
                        folders.push((FileKey::new(source.name.clone(), relative), attributes));
                    }
                }
                continue;
            }
            // Special files, such as sockets, are not backed up.
            if !entry.file_type().is_file() && !entry.file_type().is_symlink() {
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
                    let mtime = mtime_nanos(&metadata);
                    let scanned = if metadata.is_symlink() {
                        match fs::read_link(entry.path()).map(|target| target.into_os_string().into_string()) {
                            Ok(Ok(target)) => {
                                Scanned { size: target.len() as u64, mtime, content: Content::Link { target } }
                            }
                            failed => {
                                let why = match failed {
                                    Err(error) => error.to_string(),
                                    Ok(_) => "its target is not UTF-8".into(),
                                };
                                self.warnings.push(format!("skipped the link {key}: {why}"));
                                // Its last backup is kept, and it does not count as deleted.
                                self.unreadable.push((key.source, path));
                                continue;
                            }
                        }
                    } else {
                        let mode = metadata.permissions().mode().into();
                        let attributes = self.attributes(entry.path());
                        Scanned { size: metadata.len(), mtime, content: Content::File { mode, attributes } }
                    };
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

        // A restore makes the folders above a file anyway.
        let occupied: BTreeSet<&str> = self
            .files
            .keys()
            .filter(|key| key.source == source.name)
            .flat_map(|key| pattern::parents(key.path.as_str()))
            .collect();
        folders.retain(|(key, attributes)| {
            !occupied.contains(key.path.as_str()) || attributes.as_ref().is_some_and(|a| !a.is_empty())
        });
        self.folders.extend(folders);
    }

    /// `None`, with a warning, if they cannot be read.
    fn attributes(&mut self, path: &Path) -> Option<Attributes> {
        read_attributes(path)
            .map_err(|error| {
                let path = path.display();
                self.warnings.push(format!("cannot read the attributes of {path}, keeping the last ones: {error}"));
            })
            .ok()
    }

    /// Why `key`, known from the last backup, was not found. Its source must be configured.
    pub fn absence(&self, sources: &[Source], key: &FileKey) -> Absence {
        let Some(source) = Source::find(sources, &key.source) else { return Absence::Excluded };
        let path = key.path.as_str();
        let hidden = self.skipped.contains_key(&key.source)
            || self.unreadable.iter().any(|(name, folder)| *name == key.source && pattern::at_or_below(path, folder));
        if hidden {
            return Absence::Unreadable;
        }
        // Loaded by the walk. Folders it did not enter are ruled out by their own parent's file.
        let none = Ignores::default();
        let ignores = self.ignores.get(&key.source).unwrap_or(&none);
        match fs::symlink_metadata(source.path.join(path)) {
            // Selected but not found under this name: renamed in case only.
            Ok(metadata) if (metadata.is_file() || metadata.is_symlink()) && source.rules.selects(path, ignores) => {
                Absence::Deleted
            }
            Ok(metadata) if metadata.is_dir() => Absence::Deleted,
            Ok(_) => Absence::Excluded,
            Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Absence::Deleted,
            Err(_) => Absence::Unreadable,
        }
    }
}
