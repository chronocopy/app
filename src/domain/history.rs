//! How each file changed from snapshot to snapshot, and what its `~N` versions are.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{
    manifest::{FileEntry, Manifest},
    pattern::Selector,
    types::{FileKey, SnapshotId, Store},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Added,
    Modified,
    Unchanged,
    Deleted,
    NoLongerBackedUp,
}

impl Event {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Unchanged => "unchanged",
            Self::Deleted => "deleted",
            Self::NoLongerBackedUp => "no longer backed up",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Row<'a> {
    pub snapshot: SnapshotId,
    pub event: Event,
    /// Absent when the file is gone.
    pub entry: Option<&'a FileEntry>,
}

/// One distinct content of a file.
#[derive(Debug, Clone, Copy)]
pub struct Version<'a> {
    pub entry: &'a FileEntry,
    /// The snapshot that first saw it.
    pub snapshot: SnapshotId,
    /// A large file only has its newest current copy.
    pub restorable: bool,
}

#[derive(Debug, Clone, Default)]
pub struct History<'a> {
    pub rows: Vec<Row<'a>>,
}

impl<'a> History<'a> {
    /// Newest first: index 0 is `~0`. Snapshots that did not change the content add no version.
    pub fn versions(&self) -> Vec<Version<'a>> {
        let mut versions: Vec<Version> = Vec::new();
        for row in self.rows.iter().rev() {
            let Some(entry) = row.entry else { continue };
            match versions.last_mut() {
                // Walking backwards, so an earlier row of the same content moves the first sighting back.
                Some(last) if last.entry.hash == entry.hash => last.snapshot = row.snapshot,
                _ => versions.push(Version { entry, snapshot: row.snapshot, restorable: true }),
            }
        }
        let newest_current = versions.iter().position(|v| v.entry.store == Store::Current);
        for (i, version) in versions.iter_mut().enumerate() {
            version.restorable = version.entry.store != Store::Current || Some(i) == newest_current;
        }
        versions
    }
}

/// The history of every selected file. `manifests` must be sorted oldest first.
pub fn histories<'a>(manifests: &'a [Manifest], selector: &Selector) -> BTreeMap<&'a FileKey, History<'a>> {
    let mut all: BTreeMap<&FileKey, History> = BTreeMap::new();
    let mut present: BTreeSet<&FileKey> = BTreeSet::new();
    for manifest in manifests {
        let tombstoned: BTreeSet<&FileKey> = manifest.deleted.iter().map(|t| &t.file.key).collect();
        let now: BTreeSet<&FileKey> =
            manifest.files.iter().map(|f| &f.key).filter(|key| selector.selects(key)).collect();

        for key in present.difference(&now) {
            let event = if tombstoned.contains(key) { Event::Deleted } else { Event::NoLongerBackedUp };
            all.entry(key).or_default().rows.push(Row { snapshot: manifest.id, event, entry: None });
        }
        for entry in manifest.files.iter().filter(|f| now.contains(&f.key)) {
            let rows = &mut all.entry(&entry.key).or_default().rows;
            let before = rows.last().and_then(|row| row.entry);
            let event = match before {
                None => Event::Added,
                Some(before) if before.hash != entry.hash => Event::Modified,
                Some(_) => Event::Unchanged,
            };
            rows.push(Row { snapshot: manifest.id, event, entry: Some(entry) });
        }
        present = now;
    }
    all
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::{
        manifest::Tombstone,
        types::{HostName, RelPath, SourceName},
    };

    /// One snapshot per element: the content and store of `a/f`, or `None` once deleted.
    fn manifests(states: &[Option<(&str, Store)>]) -> Vec<Manifest> {
        let key = FileKey::new(SourceName::parse("a").unwrap(), RelPath::parse("f").unwrap());
        let entry = |content: &str, store| FileEntry {
            key: key.clone(),
            size: 1,
            mtime: 1,
            mode: None,
            hash: blake3::hash(content.as_bytes()).into(),
            store,
            attributes: Default::default(),
            link: None,
        };
        let mut id = SnapshotId::at(Utc::now());
        states
            .iter()
            .map(|state| {
                id = id.next();
                let files = state.iter().map(|(content, store)| entry(content, *store)).collect();
                let deleted = match state {
                    None => vec![Tombstone { file: entry("?", Store::Object), deleted_at: Utc::now() }],
                    Some(_) => vec![],
                };
                Manifest::new(HostName::parse("h").unwrap(), id, vec![], files, deleted)
            })
            .collect()
    }

    fn history(manifests: &[Manifest]) -> History<'_> {
        histories(manifests, &Selector::default()).into_values().next().unwrap_or_default()
    }

    #[test]
    fn only_content_changes_count_as_versions() {
        let object = |content| Some((content, Store::Object));
        let manifests = manifests(&[object("1"), object("1"), object("2"), None, object("2"), object("3")]);
        let history = history(&manifests);
        let events: Vec<_> = history.rows.iter().map(|row| row.event).collect();
        use Event::*;
        assert_eq!(events, [Added, Unchanged, Modified, Deleted, Added, Modified]);
        let versions = history.versions();
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[1].snapshot, history.rows[2].snapshot);
        assert!(versions.iter().all(|v| v.restorable));
    }

    #[test]
    fn a_large_file_keeps_only_its_newest_current_copy() {
        let manifests = manifests(&[
            Some(("1", Store::Object)),
            Some(("2", Store::Current)),
            Some(("3", Store::Current)),
            Some(("4", Store::Object)),
        ]);
        let versions = history(&manifests).versions();
        assert_eq!(versions.iter().map(|v| v.restorable).collect::<Vec<_>>(), [true, true, false, true]);
    }
}
