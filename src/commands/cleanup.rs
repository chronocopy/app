//! `cleanup`: drop history older than the retention period, then the stored files that only it named. With
//! `sweep`, list the whole repository and drop whatever nothing refers to.

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{Count, maintenance, report, session::Session};
use crate::domain::{
    failure::{Code, Failure},
    manifest::Manifest,
    refs::StoredFile,
    retention,
    types::{FileKey, SnapshotId},
};

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub keep_days: Option<u32>,
    pub dry_run: bool,
    pub break_lock: bool,
    /// Also remove the leftovers of interrupted runs, which only a listing of the repository finds.
    pub sweep: bool,
    pub now: DateTime<Utc>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CleanupReport {
    pub dry_run: bool,
    pub keep_days: u32,
    pub snapshots_removed: Vec<SnapshotId>,
    /// Deleted files whose kept version expires.
    pub deleted_files_expired: Vec<FileKey>,
    /// Stored files removed, and the space that frees.
    pub freed: Count,
    pub warnings: Vec<String>,
}

report!(CleanupReport => "chronocopy.cleanup/1");

pub fn run(session: &Session, options: Options) -> Result<CleanupReport> {
    let Session { repo, config, .. } = session;
    let Some(days) = options.keep_days.or(config.keep_days) else {
        let hint = "Pass --keep-days N, or set retention.keep_days in the config.";
        return Err(Failure::new(Code::Usage, "no retention period is set", hint).into());
    };
    let lock = (!options.dry_run).then(|| repo.lock_for_maintenance(&config.host, options.break_lock)).transpose()?;

    let mut hosts = maintenance::load(repo, config.jobs)?;
    let mine = hosts.entry(config.host.clone()).or_default();
    let ids: Vec<_> = mine.snapshots.iter().map(|m| m.id).collect();
    let removed = retention::expired(&ids, options.now, days);
    let (dropped, kept): (Vec<_>, Vec<_>) =
        std::mem::take(&mut mine.snapshots).into_iter().partition(|manifest| removed.contains(&manifest.id));
    mine.snapshots = kept;
    let mut named: BTreeSet<_> =
        dropped.iter().flat_map(Manifest::stored).map(|entry| StoredFile::of(&config.host, entry)).collect();

    let mut expired = BTreeSet::new();
    let edited = mine.edit(|manifest| {
        manifest.deleted.retain(|tombstone| {
            let old = retention::tombstone_expired(tombstone, options.now, days);
            if old {
                expired.insert(tombstone.file.key.clone());
                named.insert(StoredFile::of(&config.host, &tombstone.file));
            }
            !old
        });
    });

    let live = maintenance::live(&hosts);
    let stored = if options.sweep { repo.stored_files()? } else { maintenance::find_dropped(repo, named, &live)? };
    let unreferenced = maintenance::unreferenced(&stored, &live);
    let report = CleanupReport {
        dry_run: options.dry_run,
        keep_days: days,
        freed: maintenance::count(&unreferenced),
        snapshots_removed: removed,
        deleted_files_expired: expired.into_iter().collect(),
        warnings: lock.iter().flat_map(|lock| lock.recovered.iter().cloned()).collect(),
    };

    if !options.dry_run {
        session.interrupt.check()?;
        // References go before the files, so an interrupted run never leaves one dangling.
        edited.save(repo)?;
        report.snapshots_removed.iter().try_for_each(|id| repo.delete_snapshot(&config.host, *id))?;
        maintenance::remove(repo, &unreferenced, config.jobs)?;
        repo.clear_temporary()?;
    }
    Ok(report)
}
