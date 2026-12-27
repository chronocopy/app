//! The only diff engine: what a backup of `scanned` has to do, given the last manifest.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    attributes::Attributes,
    manifest::{FileEntry, FolderEntry, Manifest, Tombstone},
    refs::fold,
    size::LargeFiles,
    types::{FileKey, FileMode, RelPath, SourceName, Store},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// `attributes` is `None` if they could not be read.
    File { mode: FileMode, attributes: Option<Attributes> },
    /// A symbolic link, which is never followed.
    Link { target: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scanned {
    pub size: u64,
    pub mtime: i64,
    pub content: Content,
}

impl Scanned {
    pub fn target(&self) -> Option<&str> {
        match &self.content {
            Content::File { .. } => None,
            Content::Link { target } => Some(target),
        }
    }

    /// Where a backup puts it.
    pub fn store(&self, path: &RelPath, large: &LargeFiles) -> Store {
        match self.content {
            Content::File { .. } => large.store_for(path, self.size),
            Content::Link { .. } => Store::Link,
        }
    }

    /// `before` with what can change while size and time do not.
    fn refresh(&self, before: &FileEntry) -> FileEntry {
        match &self.content {
            Content::File { mode, attributes } => {
                let attributes = attributes.clone().unwrap_or_else(|| before.attributes.clone());
                FileEntry { mode: Some(*mode), attributes, ..before.clone() }
            }
            Content::Link { .. } => before.clone(),
        }
    }
}

/// Why a file from the last manifest is not in the scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Absence {
    Deleted,
    /// Still on disk, or its source left the config: no longer backed up.
    Excluded,
    /// Could not be looked at, so nothing is known about it.
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Added,
    Modified,
    /// Same size and time, but the large-file rules now put it elsewhere.
    Reclassified,
    /// Same size and time, hashed anyway because of `--rehash`.
    Verify,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub key: FileKey,
    pub scanned: Scanned,
    pub store: Store,
    pub change: Change,
    pub previous: Option<FileEntry>,
}

#[derive(Debug, Default)]
pub struct Plan {
    /// Files to hash and, if their content is new, copy.
    pub transfers: Vec<Transfer>,
    /// Entries to keep as they are, including those of skipped sources.
    pub kept: Vec<FileEntry>,
    /// Files whose permissions changed while size and time did not.
    pub permissions: Vec<FileEntry>,
    /// Files whose extended attributes changed while size and time did not.
    pub attributes: Vec<FileEntry>,
    /// The folders of the new snapshot, including those of skipped sources.
    pub folders: Vec<FolderEntry>,
    pub deleted: Vec<FileEntry>,
    pub dropped: Vec<FileEntry>,
    /// Earlier deletions that still stand.
    pub tombstones: Vec<Tombstone>,
}

pub struct Inputs<'a> {
    pub previous: Option<&'a Manifest>,
    pub scanned: &'a BTreeMap<FileKey, Scanned>,
    /// The folders to record, with their attributes, or `None` if those could not be read.
    pub folders: &'a BTreeMap<FileKey, Option<Attributes>>,
    pub configured: &'a BTreeSet<SourceName>,
    pub large: &'a LargeFiles,
    pub rehash: bool,
}

/// The `current/` file that a key is stored as, as far as a share can tell: names that a server may
/// treat as one have the same slot.
fn slot(key: &FileKey) -> (String, String) {
    (fold(key.source.as_str()), fold(key.path.as_str()))
}

/// `absence` is asked about files of configured sources that the scan did not find.
pub fn plan(inputs: Inputs, absence: impl Fn(&FileKey) -> Absence) -> Plan {
    let mut plan = Plan::default();
    let previous = inputs.previous.map(Manifest::files_by_key).unwrap_or_default();

    // Who owns each `current/` file: those of the last manifest, and of the tombstones it carries.
    // A second owner of one slot would overwrite the first, so it is stored with history instead.
    let mut owners: BTreeMap<(String, String), FileKey> = BTreeMap::new();
    let tombstoned = inputs.previous.iter().flat_map(|manifest| manifest.deleted.iter().map(|t| &t.file));
    for entry in previous.values().copied().chain(tombstoned).filter(|entry| entry.store == Store::Current) {
        owners.entry(slot(&entry.key)).or_insert_with(|| entry.key.clone());
    }

    for (key, scanned) in inputs.scanned {
        let mut store = scanned.store(&key.path, inputs.large);
        if store == Store::Current && owners.entry(slot(key)).or_insert_with(|| key.clone()) != key {
            store = Store::Object;
        }
        let before = previous.get(key).copied();
        let change = match before {
            None => Some(Change::Added),
            Some(b) if b.size != scanned.size || b.mtime != scanned.mtime || b.link.as_deref() != scanned.target() => {
                Some(Change::Modified)
            }
            Some(b) if b.store != store => Some(Change::Reclassified),
            Some(_) => inputs.rehash.then_some(Change::Verify),
        };
        let now = before.map(|b| scanned.refresh(b));
        if matches!(change, None | Some(Change::Verify))
            && let (Some(before), Some(now)) = (before, &now)
        {
            if now.mode.is_some_and(|mode| before.permissions_differ(mode)) {
                plan.permissions.push(now.clone());
            }
            if before.attributes != now.attributes {
                plan.attributes.push(now.clone());
            }
        }
        match change {
            Some(change) => plan.transfers.push(Transfer {
                key: key.clone(),
                scanned: scanned.clone(),
                store,
                change,
                previous: before.cloned(),
            }),
            None => plan.kept.extend(now),
        }
    }

    let why = |key: &FileKey| match inputs.configured.contains(&key.source) {
        true => absence(key),
        false => Absence::Excluded,
    };
    for (key, entry) in previous.into_iter().filter(|(key, _)| !inputs.scanned.contains_key(*key)) {
        match why(key) {
            Absence::Deleted => plan.deleted.push(entry.clone()),
            Absence::Excluded => plan.dropped.push(entry.clone()),
            Absence::Unreadable => plan.kept.push(entry.clone()),
        }
    }

    let recorded: BTreeMap<&FileKey, &FolderEntry> =
        inputs.previous.iter().flat_map(|manifest| &manifest.folders).map(|folder| (&folder.key, folder)).collect();
    plan.folders = inputs
        .folders
        .iter()
        .map(|(key, attributes)| {
            let before = || recorded.get(key).map(|folder| folder.attributes.clone());
            FolderEntry { key: key.clone(), attributes: attributes.clone().or_else(before).unwrap_or_default() }
        })
        .collect();
    let hidden =
        recorded.into_iter().filter(|(key, _)| !inputs.folders.contains_key(*key) && why(key) == Absence::Unreadable);
    plan.folders.extend(hidden.map(|(_, folder)| folder.clone()));

    // `Manifest::new` drops those whose file is live again, so a failed copy cannot lose one.
    plan.tombstones = inputs.previous.map(|m| m.deleted.clone()).unwrap_or_default();
    plan
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::{
        attributes::Value,
        types::{ContentHash, HostName, RelPath, SnapshotId},
    };

    const MODE: u32 = 0o644;
    static NO_FOLDERS: BTreeMap<FileKey, Option<Attributes>> = BTreeMap::new();

    fn file(size: u64, mode: u32) -> Scanned {
        Scanned {
            size,
            mtime: 1,
            content: Content::File { mode: mode.into(), attributes: Some(Attributes::default()) },
        }
    }

    fn tagged(value: &str) -> Attributes {
        [("user.tag".into(), Value::of(value.into()))].into_iter().collect()
    }

    /// The plan for one source `a`, in which nothing that is missing counts as deleted by the user.
    fn planned(
        previous: &Manifest,
        scanned: &BTreeMap<FileKey, Scanned>,
        folders: &BTreeMap<FileKey, Option<Attributes>>,
    ) -> Plan {
        let configured = [SourceName::parse("a").unwrap()].into();
        let large = LargeFiles::default();
        let inputs = Inputs {
            previous: Some(previous),
            scanned,
            folders,
            configured: &configured,
            large: &large,
            rehash: false,
        };
        plan(inputs, |key| match key.path.as_str().starts_with("locked") {
            true => Absence::Unreadable,
            false => Absence::Deleted,
        })
    }

    #[test]
    fn a_change_of_attributes_is_recorded_without_a_transfer() {
        let old = ["tag", "unreadable"].map(|p| FileEntry { attributes: tagged("old"), ..entry(key("a", p), 1) });
        let previous = manifest(old.to_vec(), vec![]);
        let scanned =
            |attributes| Scanned { size: 1, mtime: 1, content: Content::File { mode: MODE.into(), attributes } };
        let now = [(key("a", "tag"), scanned(Some(tagged("new")))), (key("a", "unreadable"), scanned(None))].into();
        let plan = planned(&previous, &now, &NO_FOLDERS);

        assert!(plan.transfers.is_empty());
        assert_eq!(plan.attributes.len(), 1);
        assert_eq!(plan.attributes[0].attributes, tagged("new"));
        // What could not be read stays as it was.
        assert_eq!(plan.kept[1].attributes, tagged("old"));
    }

    #[test]
    fn a_link_is_modified_when_it_points_elsewhere_and_has_no_current_copy() {
        let linked = |target: &str| Scanned { size: 500, mtime: 1, content: Content::Link { target: target.into() } };
        let before =
            FileEntry { store: Store::Link, mode: None, link: Some("old".into()), ..entry(key("a", "l"), 500) };
        let previous = manifest(vec![before], vec![]);
        let plan = planned(&previous, &[(key("a", "l"), linked("new"))].into(), &NO_FOLDERS);
        assert_eq!((plan.transfers[0].change, plan.transfers[0].store), (Change::Modified, Store::Link));
        let same = planned(&previous, &[(key("a", "l"), linked("old"))].into(), &NO_FOLDERS);
        assert!(same.transfers.is_empty() && same.attributes.is_empty() && same.permissions.is_empty());
    }

    #[test]
    fn folders_of_an_unreadable_place_are_carried_forward() {
        let folder = |path: &str| FolderEntry { key: key("a", path), attributes: tagged(path) };
        let previous = manifest(vec![], vec![]).with_folders(vec![folder("gone"), folder("locked"), folder("same")]);
        let scanned = [(key("a", "new"), Some(Attributes::default())), (key("a", "same"), None)].into();
        let plan = planned(&previous, &BTreeMap::new(), &scanned);
        let found: Vec<_> = plan.folders.iter().map(|f| (f.key.path.as_str(), f.attributes.is_empty())).collect();
        assert_eq!(found, [("new", true), ("same", false), ("locked", false)]);
    }

    fn key(source: &str, path: &str) -> FileKey {
        FileKey::new(SourceName::parse(source).unwrap(), RelPath::parse(path).unwrap())
    }

    fn entry(key: FileKey, size: u64) -> FileEntry {
        FileEntry {
            key,
            size,
            mtime: 1,
            mode: Some(MODE.into()),
            hash: blake3::hash(b"x").into(),
            store: Store::Object,
            attributes: Default::default(),
            link: None,
        }
    }

    #[test]
    fn a_permission_change_is_recorded_without_a_transfer() {
        let old = [entry(key("a", "chmod"), 1), FileEntry { mode: None, ..entry(key("a", "unknown"), 1) }];
        let previous =
            Manifest::new(HostName::parse("h").unwrap(), SnapshotId::at(Utc::now()), vec![], old.to_vec(), vec![]);
        let scanned = ["chmod", "unknown"].map(|path| (key("a", path), file(1, 0o755))).into();
        let configured = [SourceName::parse("a").unwrap()].into();
        let large = LargeFiles::default();
        let inputs = Inputs {
            previous: Some(&previous),
            scanned: &scanned,
            folders: &NO_FOLDERS,
            configured: &configured,
            large: &large,
            rehash: false,
        };
        let plan = plan(inputs, |_| Absence::Deleted);

        assert!(plan.transfers.is_empty());
        assert!(plan.kept.iter().all(|e| e.mode == Some(0o755.into())));
        // A file that had no recorded mode is filled in silently.
        assert_eq!(plan.permissions.len(), 1);
        assert_eq!(plan.permissions[0].key.path.as_str(), "chmod");
    }

    #[test]
    fn classifies_every_file() {
        let old = ["same", "changed", "gone", "excluded", "locked"].map(|p| entry(key("a", p), 10));
        let tombstones = [("back", 1), ("still-gone", 1)]
            .map(|(path, size)| Tombstone { file: entry(key("a", path), size), deleted_at: Utc::now() });
        let previous = Manifest::new(
            HostName::parse("h").unwrap(),
            SnapshotId::at(Utc::now()),
            vec![],
            old.into_iter().chain([entry(key("removed", "f"), 10)]).collect(),
            tombstones.to_vec(),
        );
        let scan = |size| file(size, MODE);
        let scanned = [("same", 10), ("changed", 11), ("new", 500), ("back", 1)]
            .map(|(path, size)| (key("a", path), scan(size)))
            .into();
        let large = LargeFiles { default_limit: 100, ..Default::default() };
        let configured = [SourceName::parse("a").unwrap()].into();
        let inputs = Inputs {
            previous: Some(&previous),
            scanned: &scanned,
            folders: &NO_FOLDERS,
            configured: &configured,
            large: &large,
            rehash: false,
        };
        let plan = plan(inputs, |key| match key.path.as_str() {
            "gone" => Absence::Deleted,
            "excluded" => Absence::Excluded,
            _ => Absence::Unreadable,
        });

        let names = |entries: &[FileEntry]| entries.iter().map(|e| e.key.to_string()).collect::<Vec<_>>();
        let transfers: Vec<_> = plan.transfers.iter().map(|t| (t.key.path.as_str(), t.change, t.store)).collect();
        assert_eq!(
            transfers,
            [
                ("back", Change::Added, Store::Object),
                ("changed", Change::Modified, Store::Object),
                ("new", Change::Added, Store::Current),
            ]
        );
        assert_eq!(names(&plan.kept), ["a/same", "a/locked"]);
        assert_eq!(names(&plan.deleted), ["a/gone"]);
        assert_eq!(names(&plan.dropped), ["a/excluded", "removed/f"]);
        let returned = entry(key("a", "back"), 1);
        let next = Manifest::new(previous.host.clone(), previous.id.next(), vec![], vec![returned], plan.tombstones);
        assert_eq!(next.deleted.len(), 1);
        assert_eq!(next.deleted[0].file.key.path.as_str(), "still-gone");
        assert_eq!(ContentHash::parse(&plan.kept[0].hash.hex()).unwrap(), plan.kept[0].hash);
    }

    fn current(key: FileKey) -> FileEntry {
        FileEntry { store: Store::Current, ..entry(key, 500) }
    }

    /// What a plan says about the store of each file, for large files of 500 bytes.
    fn stores(previous: Option<Manifest>, paths: &[&str]) -> Vec<(String, Store)> {
        let scanned = paths.iter().map(|path| (key("a", path), file(500, MODE))).collect();
        let configured = [SourceName::parse("a").unwrap()].into();
        let large = LargeFiles { default_limit: 100, ..Default::default() };
        let inputs = Inputs {
            previous: previous.as_ref(),
            scanned: &scanned,
            folders: &NO_FOLDERS,
            configured: &configured,
            large: &large,
            rehash: false,
        };
        let plan = plan(inputs, |_| Absence::Deleted);
        plan.transfers.iter().map(|t| (t.key.path.to_string(), t.store)).collect()
    }

    fn manifest(files: Vec<FileEntry>, deleted: Vec<FileEntry>) -> Manifest {
        let tombstones = deleted.into_iter().map(|file| Tombstone { file, deleted_at: Utc::now() }).collect();
        Manifest::new(HostName::parse("h").unwrap(), SnapshotId::at(Utc::now()), vec![], files, tombstones)
    }

    #[test]
    fn names_that_a_share_may_fold_together_never_share_a_current_copy() {
        use Store::{Current, Object};
        // Both are new: the first in byte order keeps the current copy.
        assert_eq!(
            stores(None, &["Report.mov", "report.mov", "other.mov"]),
            [("Report.mov".into(), Current), ("other.mov".into(), Current), ("report.mov".into(), Object)]
        );
        // Precomposed and decomposed "é" are one name to a server that changes the Unicode form.
        let forms = stores(None, &["caf\u{e9}.mov", "cafe\u{301}.mov"]);
        assert_eq!(forms.iter().filter(|(_, store)| *store == Current).count(), 1, "{forms:?}");

        // The file that already has the copy keeps it, even though it sorts after the new one: only the
        // new file is transferred, and as history.
        let before = manifest(vec![current(key("a", "report.mov"))], vec![]);
        assert_eq!(stores(Some(before), &["Report.mov", "report.mov"]), [("Report.mov".into(), Object)]);
        // A deleted file's copy is kept for its tombstone, so it is not overwritten either.
        let tombstoned = manifest(vec![], vec![current(key("a", "REPORT.MOV"))]);
        assert_eq!(stores(Some(tombstoned), &["report.mov"]), [("report.mov".into(), Object)]);
        // Two copies that already collided: one keeps it, and the other leaves it.
        let collided = manifest(vec![current(key("a", "Report.mov")), current(key("a", "report.mov"))], vec![]);
        assert_eq!(
            stores(Some(collided), &["Report.mov", "report.mov"]),
            [("report.mov".into(), Object)],
            "the first keeps its copy, so only the other one is reclassified"
        );
    }

    #[test]
    fn the_same_path_in_another_source_does_not_collide() {
        let scan = |source: &str| (key(source, "Report.mov"), file(500, MODE));
        let scanned = [scan("a"), scan("b")].into();
        let configured = ["a", "b"].map(|name| SourceName::parse(name).unwrap()).into();
        let large = LargeFiles { default_limit: 100, ..Default::default() };
        let inputs = Inputs {
            previous: None,
            scanned: &scanned,
            folders: &NO_FOLDERS,
            configured: &configured,
            large: &large,
            rehash: false,
        };
        let stores: Vec<_> = plan(inputs, |_| Absence::Deleted).transfers.iter().map(|t| t.store).collect();
        assert_eq!(stores, [Store::Current, Store::Current]);
    }
}
