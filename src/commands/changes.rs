//! `changes`: what differs between two snapshots.

use anyhow::{Result, bail};
use chrono::Local;
use schemars::JsonSchema;
use serde::Serialize;

use super::{FileInfo, report, session::Session};
use crate::domain::{
    dates::DateSpec,
    failure::{Code, Failure},
    history::{Event, histories},
    manifest::Manifest,
    pattern::Selector,
    types::SnapshotId,
};

#[derive(Debug, Default)]
pub struct Options {
    /// The snapshot before `to` if not given.
    pub from: Option<DateSpec>,
    /// The newest snapshot if not given.
    pub to: Option<DateSpec>,
    pub selector: Selector,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ChangesReport {
    /// Absent if there is no snapshot before `to`: everything counts as added then.
    pub from: Option<SnapshotId>,
    pub to: SnapshotId,
    /// As they are in `to`.
    pub added: Vec<FileInfo>,
    /// As they are in `to`.
    pub modified: Vec<FileInfo>,
    /// As they were in `from`.
    pub deleted: Vec<FileInfo>,
    /// As they were in `from`.
    pub no_longer_backed_up: Vec<FileInfo>,
    pub warnings: Vec<String>,
}

pub fn run(session: &Session, options: &Options) -> Result<ChangesReport> {
    let host = &session.config.host;
    let ids = session.repo.snapshot_ids(host)?;
    let to = options.to.as_ref().unwrap_or(&DateSpec::Back(0)).resolve(&ids, &Local)?;
    let from = match &options.from {
        Some(date) => Some(date.resolve(&ids, &Local)?),
        None => ids.iter().rev().find(|id| **id < to).copied(),
    };
    if let Some(from) = from
        && from > to
    {
        let message = format!("--from means {from}, which is later than --to, {to}");
        bail!(Failure::new(Code::Usage, message, "Give the older snapshot to --from."));
    }
    let manifests = from.into_iter().chain([to]).map(|id| session.repo.load(host, id)).collect::<Result<Vec<_>>>()?;
    let mut report = ChangesReport {
        from,
        to,
        added: vec![],
        modified: vec![],
        deleted: vec![],
        no_longer_backed_up: vec![],
        warnings: vec![],
    };
    compare(&manifests, &options.selector, &mut report);
    report.warnings = options.selector.unmatched(manifests.iter().flat_map(|m| &m.files).map(|entry| &entry.key));
    Ok(report)
}

/// Sorts the differences into `report`. `manifests` is the older snapshot, if there is one, then the newer.
fn compare(manifests: &[Manifest], selector: &Selector, report: &mut ChangesReport) {
    for (key, history) in histories(manifests, selector) {
        // Every file of either snapshot ends with a row for the newer one.
        let Some(row) = history.rows.last() else { continue };
        let list = match row.event {
            Event::Added => &mut report.added,
            Event::Modified => &mut report.modified,
            Event::Deleted => &mut report.deleted,
            Event::NoLongerBackedUp => &mut report.no_longer_backed_up,
            Event::Unchanged => continue,
        };
        // A file that is gone has its details in the older snapshot only.
        let entry = row.entry.as_ref().or_else(|| manifests.first().and_then(|older| older.file(&key)));
        list.extend(entry.map(FileInfo::from));
    }
}

report!(ChangesReport => "chronocopy.changes/1");
