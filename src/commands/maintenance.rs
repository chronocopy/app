//! What `cleanup`, `compress` and `purge` share: the whole repository in memory, changed and then written back.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;

use super::Count;
use crate::{
    domain::{
        manifest::Manifest,
        refs::{LiveSet, StoredFile},
        types::{HostName, Jobs},
    },
    infra::repo::{Found, Repo, orphans},
};

#[derive(Debug, Default)]
pub struct HostState {
    /// Oldest first.
    pub snapshots: Vec<Manifest>,
    pub inventory: Option<Manifest>,
}

impl HostState {
    pub fn manifests(&self) -> impl Iterator<Item = &Manifest> {
        self.snapshots.iter().chain(&self.inventory)
    }

    /// Runs `remove` on every manifest and returns the ones that lost entries. `remove` may only take
    /// entries out, so a changed count is what tells that a manifest changed, without a copy to compare.
    pub fn edit(&mut self, mut remove: impl FnMut(&mut Manifest)) -> Edited {
        let mut shrunk = |manifest: &mut Manifest| {
            let sizes = |manifest: &Manifest| (manifest.files.len(), manifest.deleted.len(), manifest.folders.len());
            let before = sizes(manifest);
            remove(manifest);
            (before != sizes(manifest)).then(|| manifest.clone())
        };
        let snapshots = self.snapshots.iter_mut().filter_map(&mut shrunk).collect();
        let inventory = self.inventory.as_mut().and_then(shrunk);
        Edited { snapshots, inventory }
    }
}

#[derive(Debug, Default)]
pub struct Edited {
    pub snapshots: Vec<Manifest>,
    pub inventory: Option<Manifest>,
}

impl Edited {
    pub fn save(&self, repo: &Repo) -> Result<()> {
        self.snapshots.iter().try_for_each(|manifest| repo.save_snapshot(manifest))?;
        self.inventory.iter().try_for_each(|manifest| repo.save_inventory(manifest))
    }
}

/// Fails on the first unreadable manifest: deleting without knowing every reference loses data.
pub fn load(repo: &Repo, jobs: Jobs) -> Result<BTreeMap<HostName, HostState>> {
    repo.hosts()?
        .into_iter()
        .map(|host| {
            let state = HostState { snapshots: repo.manifests(&host, jobs)?, inventory: repo.inventory_file(&host)? };
            Ok((host, state))
        })
        .collect()
}

pub fn live(states: &BTreeMap<HostName, HostState>) -> LiveSet {
    LiveSet::of(states.values().flat_map(HostState::manifests))
}

/// What is on the share of the files that removed history named and `live` does not. Looking at only these is far
/// quicker than listing the repository. `unreferenced` still has to judge what comes back.
pub fn find_dropped(repo: &Repo, mut named: BTreeSet<StoredFile>, live: &LiveSet) -> Result<Vec<Found>> {
    named.retain(|file| !live.contains(file));
    repo.find(&named)
}

/// The stored files that no manifest refers to.
pub fn unreferenced<'a>(stored: &'a [Found], live: &LiveSet) -> Vec<&'a Found> {
    orphans(stored, live.iter().map(|(file, _)| file))
}

pub fn count(found: &[&Found]) -> Count {
    found.iter().map(|found| found.size).collect()
}

pub fn remove(repo: &Repo, found: &[&Found], jobs: Jobs) -> Result<()> {
    repo.remove_all(&found.iter().map(|found| &found.file).collect::<Vec<_>>(), jobs)
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::{
        manifest::FileEntry,
        types::{FileKey, RelPath, SnapshotId, SourceName, Store},
    };

    fn manifest(id: SnapshotId, paths: &[&str]) -> Manifest {
        let files = paths
            .iter()
            .map(|path| FileEntry {
                key: FileKey::new(SourceName::parse("a").unwrap(), RelPath::parse(path).unwrap()),
                size: 1,
                mtime: 0,
                mode: None,
                hash: blake3::hash(path.as_bytes()).into(),
                store: Store::Object,
                attributes: Default::default(),
                link: None,
            })
            .collect();
        Manifest::new(HostName::parse("h").unwrap(), id, vec![], files, vec![])
    }

    #[test]
    fn only_the_manifests_that_lost_something_come_back() {
        let first = SnapshotId::at(Utc::now());
        let mut state = HostState {
            snapshots: vec![manifest(first, &["old", "kept"]), manifest(first.next(), &["kept"])],
            inventory: Some(manifest(first.next().next(), &["kept"])),
        };
        let edited = state.edit(|manifest| manifest.files.retain(|entry| entry.key.path.as_str() != "old"));
        assert_eq!(edited.snapshots.len(), 1);
        assert_eq!(edited.snapshots[0].id, first);
        assert_eq!(edited.snapshots[0].files.len(), 1);
        assert!(edited.inventory.is_none());
        assert_eq!(state.snapshots[0].files.len(), 1, "the state itself is edited too");

        assert!(state.edit(|_| {}).snapshots.is_empty(), "nothing to remove, nothing returned");
        let all = state.edit(|manifest| manifest.files.clear());
        assert_eq!((all.snapshots.len(), all.inventory.is_some()), (2, true));
    }
}
