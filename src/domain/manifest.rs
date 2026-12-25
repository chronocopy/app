//! The snapshot manifest: the full state of one host's sources at one backup run.

use std::collections::BTreeMap;

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::types::{ContentHash, FileKey, FileMode, HostName, SnapshotId, SourceName, Store};

/// Raised only when older versions could misread newer data.
pub const FORMAT: u32 = 1;

pub const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    #[serde(flatten)]
    pub key: FileKey,
    pub size: u64,
    /// Nanoseconds since the Unix epoch.
    pub mtime: i64,
    /// Absent in snapshots written before permissions were recorded.
    #[serde(default)]
    pub mode: Option<FileMode>,
    pub hash: ContentHash,
    pub store: Store,
}

impl FileEntry {
    /// Whether `mode` is a change. An entry without a recorded mode has nothing to compare.
    pub fn permissions_differ(&self, mode: FileMode) -> bool {
        self.mode.is_some_and(|recorded| recorded != mode)
    }
}

/// The last version of a file that was deleted locally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    #[serde(flatten)]
    pub file: FileEntry,
    pub deleted_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRoot {
    pub name: SourceName,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub tool_version: String,
    pub host: HostName,
    pub id: SnapshotId,
    pub sources: Vec<SourceRoot>,
    /// Sorted by key.
    pub files: Vec<FileEntry>,
    /// Sorted by key.
    pub deleted: Vec<Tombstone>,
}

impl Manifest {
    pub fn new(
        host: HostName,
        id: SnapshotId,
        sources: Vec<SourceRoot>,
        mut files: Vec<FileEntry>,
        mut deleted: Vec<Tombstone>,
    ) -> Self {
        files.sort_by(|a, b| a.key.cmp(&b.key));
        // A file that is live again is no longer deleted.
        deleted.retain(|t| files.binary_search_by(|f| f.key.cmp(&t.file.key)).is_err());
        deleted.sort_by(|a, b| a.file.key.cmp(&b.file.key));
        Self { format: FORMAT, tool_version: TOOL_VERSION.into(), host, id, sources, files, deleted }
    }

    pub fn check_format(&self) -> Result<()> {
        ensure!(
            self.format <= FORMAT,
            "snapshot {} was written by chronocopy {} in a newer format; update chronocopy",
            self.id,
            self.tool_version
        );
        Ok(())
    }

    pub fn files_by_key(&self) -> BTreeMap<&FileKey, &FileEntry> {
        self.files.iter().map(|file| (&file.key, file)).collect()
    }

    pub fn file(&self, key: &FileKey) -> Option<&FileEntry> {
        self.files.binary_search_by(|file| file.key.cmp(key)).ok().map(|i| &self.files[i])
    }

    /// Live files followed by the kept versions of deleted ones.
    pub fn stored(&self) -> impl Iterator<Item = &FileEntry> {
        self.files.iter().chain(self.deleted.iter().map(|tombstone| &tombstone.file))
    }

    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|file| file.size).sum()
    }
}

/// The keys of the files of every manifest, to tell which patterns match none of them.
pub fn keys(manifests: &[Manifest]) -> impl Iterator<Item = &FileKey> {
    manifests.iter().flat_map(|manifest| &manifest.files).map(|entry| &entry.key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(source: &str, path: &str, mode: u32) -> String {
        let hash = blake3::hash(b"x").to_hex();
        format!(
            r#"{{"source":{source:?},"path":{path:?},"size":1,"mtime":0,"mode":{mode},"hash":"{hash}","store":"object"}}"#
        )
    }

    /// Manifests live on a share that other machines write to, so they are not trusted.
    #[test]
    fn a_tampered_manifest_cannot_name_a_place_outside_a_root() {
        for (source, path) in [
            ("docs", "../x"),
            ("docs", "a/../../x"),
            ("docs", "/etc/passwd"),
            ("docs", "a//b"),
            ("docs", ""),
            ("../x", "a"),
            ("do/cs", "a"),
            ("", "a"),
        ] {
            assert!(serde_json::from_str::<FileEntry>(&entry(source, path, 0o644)).is_err(), "{source} {path}");
        }
        assert!(serde_json::from_str::<FileEntry>(&entry("docs", "a/..b/c", 0o644)).is_ok());
    }

    #[test]
    fn a_tampered_manifest_cannot_ask_for_setuid() {
        let parsed: FileEntry = serde_json::from_str(&entry("docs", "a", 0o104_755)).unwrap();
        assert_eq!(parsed.mode.map(FileMode::bits), Some(0o755));
    }
}
