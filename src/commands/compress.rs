//! `compress`: older days keep only their last snapshot.

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{Count, maintenance, report, session::Session};
use crate::domain::{
    failure::{Code, Failure},
    manifest::Manifest,
    refs::{self, StoredFile},
    retention,
    types::{FileKey, SnapshotId, Store},
};

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub after_days: Option<u32>,
    pub dry_run: bool,
    pub break_lock: bool,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CompressReport {
    pub dry_run: bool,
    pub after_days: u32,
    pub snapshots_removed: Vec<SnapshotId>,
    /// File versions that no remaining snapshot holds, so they cannot be restored any more.
    pub versions_removed: usize,
    /// The files that lose such a version.
    pub files: Vec<FileKey>,
    /// Stored files removed, and the space that frees.
    pub freed: Count,
    pub warnings: Vec<String>,
}

report!(CompressReport => "chronocopy.compress/1");

pub fn run(session: &Session, options: Options) -> Result<CompressReport> {
    let Session { repo, config, .. } = session;
    let Some(days) = options.after_days.or(config.compress_after_days) else {
        let hint = "Pass --after-days N, or set retention.compress_after_days in the config.";
        return Err(Failure::new(Code::Usage, "it is not set which days to compress", hint).into());
    };
    let lock = (!options.dry_run).then(|| repo.lock_for_maintenance(&config.host, options.break_lock)).transpose()?;
    let warnings = lock.iter().flat_map(|lock| lock.recovered.iter().cloned()).collect();

    // Without a snapshot to remove there is nothing to free, and reading every manifest takes long.
    let surplus_of = |ids: &[SnapshotId]| retention::daily_surplus(ids, options.now, days, &Local);
    if surplus_of(&repo.snapshot_ids(&config.host)?).is_empty() {
        return Ok(CompressReport {
            dry_run: options.dry_run,
            after_days: days,
            snapshots_removed: vec![],
            versions_removed: 0,
            files: vec![],
            freed: Count::default(),
            warnings,
        });
    }

    let mut hosts = maintenance::load(repo, config.jobs)?;
    let mine = hosts.entry(config.host.clone()).or_default();
    let ids: Vec<_> = mine.snapshots.iter().map(|m| m.id).collect();
    let surplus = surplus_of(&ids);
    let (removed, kept): (Vec<_>, Vec<_>) =
        std::mem::take(&mut mine.snapshots).into_iter().partition(|manifest| surplus.contains(&manifest.id));
    mine.snapshots = kept;

    // Only what the removed snapshots named is looked at; other leftovers are `cleanup --sweep`'s business.
    let live = maintenance::live(&hosts);
    let named = removed.iter().flat_map(refs::of_manifest).map(|(_, file, _)| file).collect();
    let stored = maintenance::find_dropped(repo, named, &live)?;
    // Also keeps a file that is live under another case or Unicode form of its name.
    let doomed = maintenance::unreferenced(&stored, &live);

    let held: BTreeSet<_> = hosts
        .get(&config.host)
        .into_iter()
        .flat_map(maintenance::HostState::manifests)
        .flat_map(Manifest::stored)
        .map(|entry| (&entry.key, entry.hash))
        .collect();
    let going: BTreeSet<&StoredFile> = doomed.iter().map(|found| &found.file).collect();
    // A large file has one copy, so it has one version to lose, however often it changed.
    let lost: BTreeSet<_> = removed
        .iter()
        .flat_map(Manifest::stored)
        .filter(|entry| !held.contains(&(&entry.key, entry.hash)))
        .filter(|entry| {
            entry.store != Store::Current
                || StoredFile::content(&config.host, entry).is_some_and(|file| going.contains(&file))
        })
        .map(|entry| (&entry.key, (entry.store != Store::Current).then_some(entry.hash)))
        .collect();

    let report = CompressReport {
        dry_run: options.dry_run,
        after_days: days,
        versions_removed: lost.len(),
        files: lost.iter().map(|(key, _)| (*key).clone()).collect::<BTreeSet<_>>().into_iter().collect(),
        freed: maintenance::count(&doomed),
        snapshots_removed: surplus,
        warnings,
    };

    if !options.dry_run {
        session.interrupt.check()?;
        // Manifests go before the files, so an interrupted run never leaves a reference dangling.
        report.snapshots_removed.iter().try_for_each(|id| repo.delete_snapshot(&config.host, *id))?;
        maintenance::remove(repo, &doomed, config.jobs)?;
    }
    Ok(report)
}
