//! `purge`: remove matching files from all of this host's history, on request.

use std::collections::BTreeSet;

use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;

use super::{Count, maintenance, report, session::Session};
use crate::{
    domain::{manifest::Manifest, pattern::Selector, refs, types::FileKey},
    infra::{config::Source, scan::would_back_up},
};

#[derive(Debug)]
pub struct Options {
    pub selector: Selector,
    pub dry_run: bool,
    pub break_lock: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PurgeReport {
    pub dry_run: bool,
    pub files: Vec<FileKey>,
    pub snapshots_touched: usize,
    pub freed: Count,
    pub warnings: Vec<String>,
}

report!(PurgeReport => "chronocopy.purge/1");

/// `confirm` sees exactly what would go, and stops the purge by returning an error.
pub fn run(
    session: &Session,
    options: Options,
    confirm: impl FnOnce(&PurgeReport) -> Result<()>,
) -> Result<PurgeReport> {
    let Session { repo, config, .. } = session;
    let lock = (!options.dry_run).then(|| repo.lock_for_maintenance(&config.host, options.break_lock)).transpose()?;

    let mut hosts = maintenance::load(repo, config.jobs)?;
    let mine = hosts.entry(config.host.clone()).or_default();
    let selector = &options.selector;
    let mut files = BTreeSet::new();
    let mut matched = BTreeSet::new();
    for manifest in mine.manifests() {
        for entry in manifest.stored().filter(|entry| selector.selects(&entry.key)) {
            files.insert(entry.key.clone());
            matched.extend(refs::of_entry(&config.host, entry).map(|(file, _)| file));
        }
        for folder in manifest.folders.iter().filter(|folder| selector.selects(&folder.key)) {
            files.insert(folder.key.clone());
            matched.extend(refs::of_folder(folder).map(|(file, _)| file));
        }
    }
    let unmatched = selector.unmatched(mine.manifests().flat_map(keys));
    let snapshots_touched =
        mine.snapshots.iter().filter(|manifest| keys(manifest).any(|key| selector.selects(key))).count();
    let edited = mine.edit(|manifest| {
        manifest.files.retain(|entry| !selector.selects(&entry.key));
        manifest.deleted.retain(|tombstone| !selector.selects(&tombstone.file.key));
        manifest.folders.retain(|folder| !selector.selects(&folder.key));
    });

    // Only what the matched entries named is looked at; other leftovers are `cleanup --sweep`'s business.
    let live = maintenance::live(&hosts);
    let stored = maintenance::find_dropped(repo, matched, &live)?;
    let doomed = maintenance::unreferenced(&stored, &live);

    let report = PurgeReport {
        dry_run: options.dry_run,
        snapshots_touched,
        freed: maintenance::count(&doomed),
        warnings: lock
            .iter()
            .flat_map(|lock| lock.recovered.iter().cloned())
            .chain(unmatched)
            .chain(still_backed_up(session, &files))
            .collect(),
        files: files.into_iter().collect(),
    };
    if !options.dry_run && !report.files.is_empty() {
        confirm(&report)?;
        session.interrupt.check()?;
        edited.save(repo)?;
        maintenance::remove(repo, &doomed, session.config.jobs)?;
    }
    Ok(report)
}

/// Every file and folder that a manifest names.
fn keys(manifest: &Manifest) -> impl Iterator<Item = &FileKey> {
    manifest.stored().map(|entry| &entry.key).chain(manifest.folders.iter().map(|folder| &folder.key))
}

fn still_backed_up(session: &Session, files: &BTreeSet<FileKey>) -> Vec<String> {
    let again = files
        .iter()
        .filter(|key| {
            Source::find(&session.config.sources, &key.source)
                .is_some_and(|source| would_back_up(source, key.path.as_str()))
        })
        .count();
    let these = if again == 1 { "1 file is" } else { &format!("{again} files are") };
    (again > 0)
        .then(|| format!("{these} still in a source, so the next backup will copy again what you purge"))
        .into_iter()
        .collect()
}
