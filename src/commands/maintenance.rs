//! What `cleanup` and `purge` share: the whole repository in memory, changed and then written back.

use std::collections::BTreeMap;

use anyhow::Result;

use super::Count;
use crate::{
    domain::{manifest::Manifest, refs::LiveSet, types::HostName},
    infra::repo::{Found, Repo, orphans},
};

#[derive(Debug, Clone, Default)]
pub struct HostState {
    /// Oldest first.
    pub snapshots: Vec<Manifest>,
    pub inventory: Option<Manifest>,
}

impl HostState {
    pub fn manifests(&self) -> impl Iterator<Item = &Manifest> {
        self.snapshots.iter().chain(&self.inventory)
    }

    fn manifests_mut(&mut self) -> impl Iterator<Item = &mut Manifest> {
        self.snapshots.iter_mut().chain(&mut self.inventory)
    }

    /// Edits every manifest and returns those that are now different.
    pub fn edit(&mut self, mut change: impl FnMut(&mut Manifest)) -> Edited {
        let before = self.clone();
        self.manifests_mut().for_each(&mut change);
        let snapshots = self.snapshots.iter().filter(|m| !before.snapshots.contains(m)).cloned().collect();
        let inventory = self.inventory.clone().filter(|m| before.inventory.as_ref() != Some(m));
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
pub fn load(repo: &Repo) -> Result<BTreeMap<HostName, HostState>> {
    repo.hosts()?
        .into_iter()
        .map(|host| {
            let state = HostState { snapshots: repo.manifests(&host)?, inventory: repo.inventory_file(&host)? };
            Ok((host, state))
        })
        .collect()
}

pub fn live(states: &BTreeMap<HostName, HostState>) -> LiveSet {
    LiveSet::of(states.values().flat_map(HostState::manifests))
}

/// The stored files that no manifest refers to.
pub fn unreferenced<'a>(stored: &'a [Found], live: &LiveSet) -> Vec<&'a Found> {
    orphans(stored, live.iter().map(|(file, _)| file))
}

pub fn count(found: &[&Found]) -> Count {
    found.iter().map(|found| found.size).collect()
}

pub fn remove(repo: &Repo, found: &[&Found]) -> Result<()> {
    found.iter().try_for_each(|found| repo.remove(&found.file))
}
