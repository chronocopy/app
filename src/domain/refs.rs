//! Which stored files the manifests still need. `cleanup`, `compress`, `purge`, `status` and `check` all ask here.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::{
    attributes::Attributes,
    manifest::{FileEntry, FolderEntry, Manifest},
    types::{ContentHash, FileKey, HostName, Store},
};

/// A name as a share may see it: servers may ignore case and change the Unicode form, so two names
/// that fold to the same text can be one file there.
pub fn fold(text: &str) -> String {
    text.nfc().collect::<String>().to_lowercase().nfc().collect()
}

/// One file in the repository.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum StoredFile {
    Object(ContentHash),
    Current(HostName, FileKey),
}

impl StoredFile {
    /// Where the content of a file is; a link has none.
    pub fn content(host: &HostName, entry: &FileEntry) -> Option<Self> {
        match entry.store {
            Store::Object => Some(Self::Object(entry.hash)),
            Store::Current => Some(Self::Current(host.clone(), entry.key.clone())),
            Store::Link => None,
        }
    }
}

fn values(attributes: &Attributes) -> impl Iterator<Item = (StoredFile, Expected)> {
    attributes.objects().map(|(hash, size)| (StoredFile::Object(hash), Expected { size, hash, mtime: 0 }))
}

/// Everything a file needs from the repository: its content and its large attribute values.
pub fn of_entry(host: &HostName, entry: &FileEntry) -> impl Iterator<Item = (StoredFile, Expected)> {
    let expected = Expected { size: entry.size, hash: entry.hash, mtime: entry.mtime };
    StoredFile::content(host, entry).map(|file| (file, expected)).into_iter().chain(values(&entry.attributes))
}

pub fn of_folder(folder: &FolderEntry) -> impl Iterator<Item = (StoredFile, Expected)> {
    values(&folder.attributes)
}

/// Everything a manifest needs, each with the file or folder that needs it.
pub fn of_manifest(manifest: &Manifest) -> impl Iterator<Item = (&FileKey, StoredFile, Expected)> {
    let files = manifest
        .stored()
        .flat_map(move |entry| of_entry(&manifest.host, entry).map(|(file, expected)| (&entry.key, file, expected)));
    let folders = manifest
        .folders
        .iter()
        .flat_map(|folder| of_folder(folder).map(|(file, expected)| (&folder.key, file, expected)));
    files.chain(folders)
}

/// What a referenced stored file should contain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Expected {
    pub size: u64,
    pub hash: ContentHash,
    pub mtime: i64,
}

/// The stored files referenced by a set of manifests, each counted once.
#[derive(Debug, Default)]
pub struct LiveSet(BTreeMap<StoredFile, (Expected, chrono::DateTime<chrono::Utc>)>);

impl LiveSet {
    pub fn of<'a>(manifests: impl IntoIterator<Item = &'a Manifest>) -> Self {
        let mut set = Self::default();
        manifests.into_iter().for_each(|manifest| set.add_manifest(manifest));
        set
    }

    /// Adds everything a manifest names.
    pub fn add_manifest(&mut self, manifest: &Manifest) {
        of_manifest(manifest).for_each(|(_, file, expected)| self.insert(manifest, file, expected));
    }

    /// Adds some of a manifest's entries. A current copy is described by the newest manifest naming it.
    pub fn add<'a>(&mut self, manifest: &Manifest, entries: impl IntoIterator<Item = &'a FileEntry>) {
        for (file, expected) in entries.into_iter().flat_map(|entry| of_entry(&manifest.host, entry)) {
            self.insert(manifest, file, expected);
        }
    }

    pub fn add_folders(&mut self, manifest: &Manifest) {
        for (file, expected) in manifest.folders.iter().flat_map(of_folder) {
            self.insert(manifest, file, expected);
        }
    }

    fn insert(&mut self, manifest: &Manifest, file: StoredFile, expected: Expected) {
        let time = manifest.id.time();
        let slot = self.0.entry(file).or_insert((expected, time));
        if time > slot.1 {
            *slot = (expected, time);
        }
    }

    pub fn contains(&self, file: &StoredFile) -> bool {
        self.0.contains_key(file)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&StoredFile, Expected)> {
        self.0.iter().map(|(file, (expected, _))| (file, *expected))
    }

    pub fn size(&self) -> u64 {
        self.iter().map(|(_, expected)| expected.size).sum()
    }

    /// Bytes of the files in `self` that none of `others` holds.
    pub fn size_without(&self, others: &[&LiveSet]) -> u64 {
        self.iter()
            .filter(|(file, _)| !others.iter().any(|other| other.contains(file)))
            .map(|(_, expected)| expected.size)
            .sum()
    }
}

/// How much history files share content, over one host's snapshots. Only files that keep history count:
/// large current-only files have none to share.
///
/// `logical_bytes` is what the snapshots add up to if each were a full copy, `unique_bytes` what is stored.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct Dedup {
    pub logical_bytes: u64,
    pub unique_bytes: u64,
    /// `logical_bytes / unique_bytes`; absent when nothing is stored.
    pub ratio: Option<f64>,
}

impl Dedup {
    pub fn of(manifests: &[Manifest]) -> Self {
        let logical_bytes = manifests
            .iter()
            .flat_map(Manifest::stored)
            .filter(|entry| entry.store == Store::Object)
            .map(|entry| entry.size)
            .sum();
        // File content only, so not the attribute values that are objects too.
        let unique_bytes = manifests
            .iter()
            .flat_map(Manifest::stored)
            .filter(|entry| entry.store == Store::Object)
            .map(|entry| (entry.hash, entry.size))
            .collect::<BTreeMap<_, _>>()
            .values()
            .sum();
        let ratio = (unique_bytes > 0).then_some(logical_bytes as f64 / unique_bytes as f64);
        Self { logical_bytes, unique_bytes, ratio }
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::types::{HostName, RelPath, SnapshotId, SourceName};

    fn entry(path: &str, content: &str, store: Store) -> FileEntry {
        FileEntry {
            key: FileKey::new(SourceName::parse("a").unwrap(), RelPath::parse(path).unwrap()),
            size: content.len() as u64,
            mtime: 0,
            mode: None,
            hash: blake3::hash(content.as_bytes()).into(),
            store,
            attributes: Attributes::default(),
            link: None,
        }
    }

    fn snapshots(contents: &[Vec<FileEntry>]) -> Vec<Manifest> {
        let mut id = SnapshotId::at(Utc::now());
        contents
            .iter()
            .map(|files| {
                id = id.next();
                Manifest::new(HostName::parse("h").unwrap(), id, vec![], files.clone(), vec![])
            })
            .collect()
    }

    #[test]
    fn nothing_stored_has_no_ratio() {
        assert_eq!(Dedup::of(&[]).ratio, None);
    }

    #[test]
    fn identical_files_in_one_snapshot_count_twice() {
        let dedup =
            Dedup::of(&snapshots(&[vec![entry("x", "abcd", Store::Object), entry("y", "abcd", Store::Object)]]));
        assert_eq!((dedup.logical_bytes, dedup.unique_bytes, dedup.ratio), (8, 4, Some(2.0)));
    }

    #[test]
    fn an_unchanged_file_in_every_snapshot_is_stored_once() {
        let same = vec![entry("x", "abcd", Store::Object)];
        let dedup =
            Dedup::of(&snapshots(&[same.clone(), same.clone(), same, vec![entry("x", "abcdef", Store::Object)]]));
        assert_eq!((dedup.logical_bytes, dedup.unique_bytes), (18, 10));
    }

    #[test]
    fn current_only_files_are_left_out() {
        let dedup = Dedup::of(&snapshots(&[vec![entry("big", "abcd", Store::Current)]]));
        assert_eq!((dedup.logical_bytes, dedup.unique_bytes, dedup.ratio), (0, 0, None));
    }
}
