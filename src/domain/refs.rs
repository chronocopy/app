//! Which stored files the manifests still need. `cleanup`, `purge`, `status` and `check` all ask here.

use std::collections::BTreeMap;

use super::{
    manifest::{FileEntry, Manifest},
    types::{ContentHash, FileKey, HostName, Store},
};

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
