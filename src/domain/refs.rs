//! Which stored files the manifests still need. `cleanup`, `compress`, `purge`, `status` and `check` all ask here.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::{
    manifest::{FileEntry, Manifest},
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
    pub fn of(host: &HostName, entry: &FileEntry) -> Self {
        match entry.store {
            Store::Object => Self::Object(entry.hash),
            Store::Current => Self::Current(host.clone(), entry.key.clone()),
        }
    }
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
        manifests.into_iter().for_each(|manifest| set.add(manifest, manifest.stored()));
        set
    }

    /// Adds some of a manifest's entries. A current copy is described by the newest manifest naming it.
    pub fn add<'a>(&mut self, manifest: &Manifest, entries: impl IntoIterator<Item = &'a FileEntry>) {
        let time = manifest.id.time();
        for entry in entries {
            let expected = Expected { size: entry.size, hash: entry.hash, mtime: entry.mtime };
            let slot = self.0.entry(StoredFile::of(&manifest.host, entry)).or_insert((expected, time));
            if time > slot.1 {
                *slot = (expected, time);
            }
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
        let unique_bytes = LiveSet::of(manifests)
            .iter()
            .filter(|(file, _)| matches!(file, StoredFile::Object(_)))
            .map(|(_, expected)| expected.size)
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
