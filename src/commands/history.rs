//! `snapshots`, `ls`, `versions` and `repo hosts`: reading what the snapshots hold.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use anyhow::Result;
use chrono::{DateTime, FixedOffset, Local, Utc};
use schemars::JsonSchema;
use serde::Serialize;

use super::{Count, FileInfo, FolderTotal, Freshness, Report, by_folder, local_time, report, session::Session};
use crate::domain::{
    dates::DateSpec,
    history::{Event, History, Version, histories},
    manifest::{self, FileEntry, Manifest},
    pattern::Selector,
    refs::{Dedup, LiveSet},
    types::{FileKey, SnapshotId, SourceName},
};

#[derive(Debug, Serialize, JsonSchema)]
pub struct HostInfo {
    pub name: String,
    /// The `host` of this config.
    pub this_mac: bool,
    pub snapshots: usize,
    pub latest: Option<DateTime<FixedOffset>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct HostsReport {
    /// In name order.
    pub hosts: Vec<HostInfo>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SnapshotInfo {
    pub id: SnapshotId,
    pub time: DateTime<FixedOffset>,
    /// `~0` is the newest.
    pub index: String,
    pub files: usize,
    pub bytes: u64,
    /// Content that the snapshot before did not have.
    pub new_bytes: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListReport {
    pub host: String,
    /// Oldest first.
    pub snapshots: Vec<SnapshotInfo>,
    /// Every stored byte that this host's snapshots refer to, each counted once.
    pub stored_bytes: u64,
    pub dedup: Dedup,
    pub freshness: Freshness,
    pub warnings: Vec<String>,
}

impl Report for ListReport {
    const SCHEMA: &'static str = "chronocopy.list/1";

    fn warnings(&self) -> &[String] {
        &self.warnings
    }

    fn stale(&self) -> bool {
        self.freshness.stale
    }
}

/// Who has backups here. Reads only the names of the snapshots, not the manifests.
pub fn hosts(session: &Session) -> Result<HostsReport> {
    let hosts = session
        .repo
        .hosts()?
        .into_iter()
        .map(|host| {
            let ids = session.repo.snapshot_ids(&host)?;
            Ok(HostInfo {
                name: host.to_string(),
                this_mac: host == session.config.host,
                snapshots: ids.len(),
                latest: ids.last().map(|id| local_time(id.time())),
            })
        })
        .collect::<Result<_>>()?;
    Ok(HostsReport { hosts, warnings: vec![] })
}

/// One row per snapshot, oldest first, as `manifests` must be.
pub fn snapshot_infos(manifests: &[Manifest]) -> Vec<SnapshotInfo> {
    let mut seen = BTreeSet::new();
    manifests
        .iter()
        .enumerate()
        .map(|(i, manifest)| {
            let now: BTreeSet<_> = manifest.stored().map(|entry| entry.hash).collect();
            let mut counted = BTreeSet::new();
            let new_bytes = manifest
                .files
                .iter()
                .filter(|entry| !seen.contains(&entry.hash) && counted.insert(entry.hash))
                .map(|entry| entry.size)
                .sum();
            seen = now;
            SnapshotInfo {
                id: manifest.id,
                time: local_time(manifest.id.time()),
                index: format!("~{}", manifests.len() - 1 - i),
                files: manifest.files.len(),
                bytes: manifest.total_size(),
                new_bytes,
            }
        })
        .collect()
}

pub fn list(session: &Session, now: DateTime<Utc>, max_age: Option<Duration>) -> Result<ListReport> {
    let manifests = session.repo.manifests(&session.config.host, session.config.jobs)?;
    let snapshots = snapshot_infos(&manifests);
    let freshness = Freshness::of(manifests.last().map(|m| m.id.time()), now, max_age);
    Ok(ListReport {
        host: session.config.host.to_string(),
        snapshots,
        stored_bytes: LiveSet::of(&manifests).size(),
        dedup: Dedup::of(&manifests),
        warnings: freshness.warning().into_iter().collect(),
        freshness,
    })
}

/// Picks `~back` of each file. Returns the picks and what has to be said about the rest.
pub fn pick_versions<'a>(manifests: &'a [Manifest], selector: &Selector, back: usize) -> Picks<'a> {
    let mut picks = Picks::default();
    for (key, history) in histories(manifests, selector) {
        match history.versions().into_iter().nth(back) {
            None => picks.too_few.push(key.clone()),
            Some(version) if version.restorable => picks.found.push(version),
            Some(_) => picks.current_only.push(key.clone()),
        }
    }
    picks
}

#[derive(Debug, Default)]
pub struct Picks<'a> {
    pub found: Vec<Version<'a>>,
    pub too_few: Vec<FileKey>,
    /// Large files, whose older content was overwritten.
    pub current_only: Vec<FileKey>,
}

impl Picks<'_> {
    pub fn warnings(&self, back: usize) -> Vec<String> {
        let name = |keys: &[FileKey]| keys.iter().map(FileKey::to_string).collect::<Vec<_>>().join(", ");
        let too_few = (!self.too_few.is_empty())
            .then(|| format!("skipped, there is no version ~{back} of {}", name(&self.too_few)));
        let current_only = (!self.current_only.is_empty()).then(|| {
            format!(
                "skipped, large files keep only their newest copy, so ~{back} is gone: {}",
                name(&self.current_only)
            )
        });
        too_few.into_iter().chain(current_only).collect()
    }
}

#[derive(Debug, Default)]
pub struct LsOptions {
    pub date: Option<DateSpec>,
    pub version: Option<usize>,
    pub deleted: bool,
    /// Add the files up by folder, this many deep, instead of listing them.
    pub level: Option<usize>,
    pub selector: Selector,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LsFile {
    #[serde(flatten)]
    pub file: FileInfo,
    /// Only with `--deleted`.
    pub deleted_at: Option<DateTime<FixedOffset>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LsReport {
    /// Absent with `--version`, where each file has its own.
    pub snapshot: Option<SnapshotId>,
    /// Empty with `--level`.
    pub files: Vec<LsFile>,
    /// Only with `--level`: the files added up by source and folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<LsSource>>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LsSource {
    pub name: SourceName,
    /// In path order, the source itself last. Empty at level 0.
    pub folders: Vec<FolderTotal>,
    pub total: Count,
}

fn by_source<'a>(entries: impl IntoIterator<Item = &'a FileEntry>, level: usize) -> Vec<LsSource> {
    let mut sources = BTreeMap::<&SourceName, Vec<_>>::new();
    for entry in entries {
        sources.entry(&entry.key.source).or_default().push((&entry.key.path, entry.size));
    }
    sources
        .into_iter()
        .map(|(name, files)| LsSource {
            name: name.clone(),
            total: files.iter().map(|(_, size)| *size).collect(),
            folders: by_folder(files, level),
        })
        .collect()
}

/// The snapshot a date means, or the newest one.
pub fn resolve(session: &Session, date: Option<&DateSpec>) -> Result<Manifest> {
    let ids = session.repo.snapshot_ids(&session.config.host)?;
    let id = date.unwrap_or(&DateSpec::Back(0)).resolve(&ids, &Local)?;
    session.repo.load(&session.config.host, id)
}

/// A file picked from a snapshot, with when it was deleted if it is one of the deleted ones.
pub type Picked<'a> = (&'a FileEntry, Option<DateTime<Utc>>);

/// The files of a snapshot, or with `deleted` its kept deleted ones, that the patterns pick, and a warning
/// for each pattern that picks none.
pub fn select<'a>(manifest: &'a Manifest, selector: &Selector, deleted: bool) -> (Vec<Picked<'a>>, Vec<String>) {
    let all = || {
        let live = (!deleted).then_some(&manifest.files).into_iter().flatten().map(|entry| (entry, None));
        let kept = deleted.then_some(&manifest.deleted).into_iter().flatten();
        live.chain(kept.map(|tombstone| (&tombstone.file, Some(tombstone.deleted_at))))
    };
    let folders = (!deleted).then_some(&manifest.folders).into_iter().flatten().map(|folder| &folder.key);
    let warnings = selector.unmatched(all().map(|(entry, _)| &entry.key).chain(folders));
    (all().filter(|(entry, _)| selector.selects(&entry.key)).collect(), warnings)
}

fn ls_report(
    snapshot: Option<SnapshotId>,
    picked: Vec<Picked>,
    level: Option<usize>,
    warnings: Vec<String>,
) -> LsReport {
    let listed = |(entry, deleted_at): Picked| LsFile { file: entry.into(), deleted_at: deleted_at.map(local_time) };
    let (files, sources) = match level {
        Some(level) => (Vec::new(), Some(by_source(picked.into_iter().map(|(entry, _)| entry), level))),
        None => (picked.into_iter().map(listed).collect(), None),
    };
    LsReport { snapshot, files, sources, warnings }
}

pub fn ls(session: &Session, options: &LsOptions) -> Result<LsReport> {
    let selector = &options.selector;
    if let Some(back) = options.version {
        let manifests = session.repo.manifests(&session.config.host, session.config.jobs)?;
        let picks = pick_versions(&manifests, selector, back);
        let warnings = selector.unmatched(manifest::keys(&manifests)).into_iter().chain(picks.warnings(back)).collect();
        let picked = picks.found.iter().map(|version| (version.entry, None)).collect();
        return Ok(ls_report(None, picked, options.level, warnings));
    }
    let manifest = resolve(session, options.date.as_ref())?;
    let (picked, warnings) = select(&manifest, selector, options.deleted);
    Ok(ls_report(Some(manifest.id), picked, options.level, warnings))
}

#[derive(Debug, Default)]
pub struct VersionsOptions {
    pub selector: Selector,
    /// Also show snapshots where nothing changed.
    pub all: bool,
    pub since: Option<DateSpec>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct VersionRow {
    /// The `~N` that `restore --version` takes; absent once the file is gone.
    pub ver: Option<usize>,
    pub snapshot: SnapshotId,
    pub time: DateTime<FixedOffset>,
    pub change: Event,
    /// Absent once the file is gone.
    pub file: Option<FileInfo>,
    /// False for an overwritten version of a large file.
    pub restorable: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FileVersions {
    #[serde(flatten)]
    pub key: FileKey,
    /// Oldest first.
    pub rows: Vec<VersionRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct VersionsReport {
    pub files: Vec<FileVersions>,
    pub warnings: Vec<String>,
}

fn rows(history: History) -> Vec<VersionRow> {
    let versions = history.versions();
    // Rows run oldest first, so the numbers count down each time the content changes.
    let mut number = versions.len();
    history
        .rows
        .into_iter()
        .map(|row| {
            if let Some(entry) = row.entry
                && versions.get(number).is_none_or(|v| v.entry.hash != entry.hash)
            {
                number = number.saturating_sub(1);
            }
            let version = row.entry.and_then(|_| versions.get(number));
            VersionRow {
                ver: version.map(|_| number),
                snapshot: row.snapshot,
                time: local_time(row.snapshot.time()),
                change: row.event,
                restorable: version.is_some_and(|v| v.restorable),
                file: row.entry.map(FileInfo::from),
            }
        })
        .collect()
}

pub fn versions(session: &Session, options: &VersionsOptions) -> Result<VersionsReport> {
    let manifests = session.repo.manifests(&session.config.host, session.config.jobs)?;
    versions_of(&manifests, options)
}

/// `versions` over manifests that are loaded already, oldest first.
pub fn versions_of(manifests: &[Manifest], options: &VersionsOptions) -> Result<VersionsReport> {
    let ids: Vec<_> = manifests.iter().map(|m| m.id).collect();
    let since = options.since.as_ref().map(|date| date.start(&ids, &Local)).transpose()?;
    let files = histories(manifests, &options.selector)
        .into_iter()
        .map(|(key, history)| {
            let mut rows = rows(history);
            rows.retain(|row| {
                (options.all || row.change != Event::Unchanged)
                    && since.is_none_or(|since| row.snapshot.time() >= since)
            });
            FileVersions { key: key.clone(), rows }
        })
        .filter(|file| !file.rows.is_empty())
        .collect();
    let warnings = options.selector.unmatched(manifest::keys(manifests));
    Ok(VersionsReport { files, warnings })
}

report!(
    HostsReport => "chronocopy.hosts/1",
    LsReport => "chronocopy.ls/1",
    VersionsReport => "chronocopy.versions/1"
);

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::domain::types::{HostName, RelPath, SourceName, Store};

    #[test]
    fn rows_carry_the_number_that_restore_takes() {
        let key = FileKey::new(SourceName::parse("a").unwrap(), RelPath::parse("f").unwrap());
        let mut id = SnapshotId::at(Utc::now());
        let manifests: Vec<_> = ["1", "1", "2", "3", "3"]
            .iter()
            .map(|content| {
                id = id.next();
                let entry = FileEntry {
                    key: key.clone(),
                    size: 1,
                    mtime: 0,
                    mode: None,
                    hash: blake3::hash(content.as_bytes()).into(),
                    store: Store::Object,
                    attributes: Default::default(),
                    link: None,
                };
                Manifest::new(HostName::parse("h").unwrap(), id, vec![], vec![entry], vec![])
            })
            .collect();
        let history = histories(&manifests, &Selector::default()).remove(&key).unwrap();
        let numbers: Vec<_> = rows(history).iter().map(|row| row.ver).collect();
        assert_eq!(numbers, [Some(2), Some(2), Some(1), Some(0), Some(0)]);
    }
}
